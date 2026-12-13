//! Decoding of known functions and seeds off the UI thread.
//!
//! This module contains the coverage checks and whole-program passes that the background worker
//! (`background`) uses. The prepared inputs are in `inputs`. The reference walk that decoding
//! follows is in `walk`.

pub mod background;
pub mod inputs;
mod walk;

use kirin_core::program::Program;

//
// MARK: Coverage
//

/// Returns the start of the function that contains `address` if the function is not fully decoded.
pub fn undecoded_function(program: &Program, address: u64) -> Option<u64> {
    let function = program.function_at(address)?;
    (!function_complete(program, function)).then_some(function.start)
}

/// Returns `true` if `function` is decoded, either through its blocks or through its extent.
///
/// A function has blocks only when all of its instructions have control flow. Checking blocks
/// instead of the extent leaves embedded data (e.g. literal pools) undecoded.
///
/// Each seed or inner entry inside the extent must be decoded too.
fn function_complete(program: &Program, function: &kirin_core::program::Function) -> bool {
    if program
        .seeds
        .range(function.start..function.end)
        .map(|(seed, _)| seed)
        .chain(program.inner_entries.range(function.start..function.end))
        .any(|root| !decoded_at(program, *root))
    {
        return false;
    }
    if !function.blocks.is_empty() {
        return function
            .blocks
            .iter()
            .all(|block| covered(program, block.start..block.end));
    }
    covered(program, function.start..function.end)
}

/// Returns `true` if an instruction starts at or contains `address`.
fn decoded_at(program: &Program, address: u64) -> bool {
    let next = program
        .instructions
        .partition_point(|i| i.address <= address);
    program.instructions[..next]
        .last()
        .is_some_and(|i| address < i.address.saturating_add(i.bytes.len() as u64))
}

/// Returns `true` if instructions cover `range` without a gap.
fn covered(program: &Program, range: std::ops::Range<u64>) -> bool {
    program.instructions.covers(range)
}

/// Returns `true` if `address` lies within the known code span of an executable region.
///
/// The span runs from the first known function start to the last known function end in that
/// region. Data often follows code in one executable region of a raw image. Without this bound, an odd
/// pointer to a string there would be decoded as a Thumb function.
pub(crate) fn code_span(program: &Program, address: u64) -> bool {
    let Some(region) = program
        .regions
        .iter()
        .find(|r| r.executable && r.contains(address))
    else {
        return false;
    };
    let mut known = program
        .functions
        .iter()
        .filter(|f| region.contains(f.start));
    let Some(first) = known.next() else {
        return false;
    };
    let (start, end) = known.fold((first.start, first.end), |(s, e), f| {
        (s.min(f.start), e.max(f.end))
    });
    start <= address && address < end
}

//
// MARK: Function discovery
//

/// Returns the code addresses found from pointers in data, outside every known function.
///
/// Function discovery treats these addresses as entries.
///
/// - Only raw images are scanned. Discovery already reads the symbols and relocations of object
///   files.
/// - An ARM pointer with the Thumb bit set is code by construction. The returned address still has
///   the bit set, which marks Thumb.
/// - Other pointers count only when the image separates executable regions from data. In a single
///   executable region, a pointer to a string would also be taken for code.
pub(crate) fn pointer_seeds(program: &Program) -> Vec<u64> {
    use kirin_core::data::{DataType, Scalar};
    if program.raw_image.is_none() {
        return vec![];
    }

    let arm = program.arm32();
    let partitioned = program.regions.iter().any(|r| !r.executable);
    let executable = |address: u64| code_span(program, address);
    let claimed = |address: u64| {
        program
            .functions
            .iter()
            .any(|f| f.start <= address && address < f.end.max(f.start + 1))
            || program
                .data
                .iter()
                .any(|d| d.address <= address && address < d.address + d.bytes.len() as u64)
    };
    let mut seeds = std::collections::BTreeSet::new();

    for item in program.data.iter() {
        if item.kind != DataType::Scalar(Scalar::Pointer) {
            continue;
        }
        let Some(value) = Scalar::Pointer.read(&item.bytes, program.layout) else {
            continue;
        };
        let target = if arm && value & 1 == 1 {
            value & !1
        } else if partitioned {
            value
        } else {
            continue;
        };
        if target >= 0x1000 && executable(target) && !claimed(target) {
            seeds.insert(value);
        }
    }

    seeds.into_iter().collect()
}

/// Functions added or changed by `call_targets` and `walk_entries`.
struct NewFunctions {
    /// Starts of the functions that were added.
    added: Vec<u64>,

    /// Functions whose code changed and must be decoded again.
    changed: Vec<u64>,
}

/// Adds functions at the targets of decoded direct calls that discovery may not have followed.
///
/// Kuna's raw discovery follows direct calls. Its object discovery fills gaps with extents that can
/// span several functions.
///
/// - A call target splits a function that the engine named (`sub_<address>`) when no decoded
///   instruction starts at the target. In a raw image, a call target splits any function.
/// - On architectures with several instruction sets, the mode of the callee comes from the call. A
///   function decoded in another mode is cleared and reported as changed so that it is decoded
///   again.
fn call_targets(program: &mut Program) -> NewFunctions {
    use kirin_core::program::ReferenceKind;
    let mut targets = std::collections::BTreeMap::new();

    for instruction in &program.instructions {
        if instruction.reference_kind != ReferenceKind::Call {
            continue;
        }
        let Some(target) = instruction.target else {
            continue;
        };
        let isa = kirin_analysis::isa::call_target(program, instruction);
        targets.entry(target).or_insert(isa);
    }
    add_functions(program, targets)
}

/// Adds a function at every entry that the reference walk of a raw image found.
///
/// A raw image has no functions of its own, so its functions are the entries of the walk. The
/// entries do not depend on which code was decoded first. Entries that are seeds are skipped,
/// because the code of a seed belongs to no function. Entries that already start a function are
/// skipped too.
fn walk_entries(
    program: &mut Program,
    code: &kirin_analysis::references::WalkedCode,
) -> NewFunctions {
    let entries = code
        .entries()
        .filter(|entry| {
            !program.seeds.contains_key(entry)
                && program
                    .functions
                    .binary_search_by_key(entry, |f| f.start)
                    .is_err()
        })
        .map(|entry| (entry, None))
        .collect();
    add_functions(program, entries)
}

/// Returns the subset of `addresses` that need to be decoded again.
///
/// Includes addresses where the walk found a jump table or where the listing of `program` lacks
/// the instruction or reads it differently. The listing reads an instruction differently when it decodes the instruction with another length
/// or lacks a reference that the walk found from it. Code that was decoded before the walk reached
/// it (e.g. the startup decode) lacks those references.
fn unlisted(
    program: &Program,
    code: &kirin_analysis::references::WalkedCode,
    addresses: Vec<u64>,
) -> Vec<u64> {
    addresses
        .into_iter()
        .filter(|address| {
            if code.table(*address).is_some() {
                return true;
            }
            let walked = code
                .instructions(*address..address + 1)
                .next()
                .map(|(_, length)| length as usize);
            let listed = program
                .instructions
                .binary_search_by_key(address, |i| i.address)
                .ok()
                .map(|index| &program.instructions[index]);
            walked != listed.map(|instruction| instruction.bytes.len())
                || listed.is_some_and(|instruction| {
                    lacks_references(instruction, code.references(*address))
                })
        })
        .collect()
}

/// Returns `true` if `instruction` lacks a reference that the walk found from it.
///
/// The check covers reads, writes, and addresses. For an instruction without a static target, it
/// also covers the target if the walk resolved exactly one call or branch from it.
fn lacks_references(
    instruction: &kirin_core::program::Instruction,
    references: &[(u64, kirin_core::program::ReferenceKind)],
) -> bool {
    use kirin_core::program::ReferenceKind::{Address, Branch, Call, Read, Write};
    let single = |kind| references.iter().filter(|(_, k)| *k == kind).count() == 1;
    references.iter().any(|&(address, kind)| {
        matches!(kind, Read | Write | Address)
            && !instruction
                .memory_references
                .iter()
                .any(|r| r.address == address && r.kind == kind)
    }) || (instruction.target.is_none() && (single(Call) || single(Branch)))
}

/// Returns the functions whose code covers `addresses`.
///
/// An address is covered by the nearest function that starts before it, if the address is before
/// the end of that function. In a raw image, the end is ignored, because code can run past the
/// decoded extent.
fn owners(program: &Program, addresses: &[u64]) -> std::collections::BTreeSet<u64> {
    let raw = program.raw_image.is_some();
    addresses
        .iter()
        .filter_map(|address| {
            let index = program.functions.partition_point(|f| f.start <= *address);
            let function = &program.functions[index.checked_sub(1)?];
            (raw || *address < function.end).then_some(function.start)
        })
        .collect()
}

// Adds a function at each start in `starts` in the mode given for it.
//
// A start inside a function splits that function, which is then reported as changed.
fn add_functions(
    program: &mut Program,
    starts: std::collections::BTreeMap<u64, Option<String>>,
) -> NewFunctions {
    use kirin_core::program::Function;
    let mut result = NewFunctions {
        added: vec![],
        changed: vec![],
    };
    let raw = program.raw_image.is_some();

    for (target, isa) in starts {
        // Code in a raw image may be in its first page (e.g. in firmware based at zero). In
        // other programs, a call there targets an unresolved null.
        if (target < 0x1000 && !raw)
            || !program
                .regions
                .iter()
                .any(|r| r.executable && r.contains(target))
        {
            continue;
        }
        let index = program.functions.partition_point(|f| f.start < target);
        if program
            .functions
            .get(index)
            .is_some_and(|f| f.start == target)
        {
            if let Some(isa) = isa
                && set_mode(program, target, &isa)
            {
                result.changed.push(target);
            }
            continue;
        }

        // Decoding from inside a listed instruction would read other bytes than the listing shows,
        // so no function starts there.
        let next = program
            .instructions
            .partition_point(|i| i.address <= target);
        if program.instructions[..next]
            .last()
            .is_some_and(|i| i.address < target && target < i.address + i.bytes.len() as u64)
        {
            continue;
        }
        let containing = index
            .checked_sub(1)
            .map(|i| &program.functions[i])
            .filter(|f| target < f.end);
        let end = match containing {
            Some(function) => {
                let named = function.name == format!("sub_{:x}", function.start);
                let reached = program.instructions[..next]
                    .last()
                    .is_some_and(|i| i.address == target);
                // In a raw image, a split does not depend on whether the function was decoded
                // before its callee was known.
                if !raw && (!named || reached) {
                    continue;
                }
                function.end
            }

            // The new function extends up to the next function or the code of a seed.
            None => program
                .functions
                .get(index)
                .map_or(u64::MAX, |f| f.start)
                .min(next_free_seed(program, target))
                .min(program.mapped_end(target, true).unwrap_or(target)),
        };
        if end <= target {
            continue;
        }
        if containing.is_some() {
            let function = &mut program.functions[index - 1];
            function.end = target;
            function.blocks.clear();
            result.changed.push(function.start);
        }
        program.functions.insert(
            index,
            Function {
                name: format!("sub_{target:x}"),
                start: target,
                end,
                blocks: vec![],
                isa,
                noreturn: false,
                name_source: Default::default(),
            },
        );
        result.added.push(target);
    }

    if !result.added.is_empty() || !result.changed.is_empty() {
        program.revision += 1;
    }

    result
}

//
// MARK: Seeds
//

/// Returns the job to queue for the user seed at `start`.
///
/// - If a function extent contains the seed, the job is that function, which decodes the seed as
///   part of its code.
/// - Otherwise, the job is the seed itself, whose code belongs to no function.
/// - If a function starts at `start`, choosing `isa` changes its mode.
///
/// # Returns
///
/// Returns `None` in these cases:
///
/// - The seed is outside executable memory.
/// - The seed is already decoded.
/// - A function starts at `start`, and either no mode is chosen or the chosen mode is already set.
pub(crate) fn seed_job(program: &mut Program, start: u64, isa: Option<&str>) -> Option<u64> {
    if !program
        .regions
        .iter()
        .any(|r| r.executable && r.contains(start))
    {
        return None;
    }

    let index = program.functions.partition_point(|f| f.start < start);

    if program
        .functions
        .get(index)
        .is_some_and(|f| f.start == start)
    {
        let isa = isa?;
        if program.functions[index].isa.as_deref() == Some(isa) {
            return None;
        }
        program.functions[index].isa = None;
        if set_mode(program, start, isa) {
            program.revision += 1;
            return Some(start);
        }
        return None;
    }

    if decoded_at(program, start) {
        return None;
    }

    Some(program.function_at(start).map_or(start, |f| f.start))
}

/// Returns the first seed after `address` that is outside every function.
///
/// The code of such a seed is in no function extent.
fn next_free_seed(program: &Program, address: u64) -> u64 {
    kirin_analysis::free_seeds(program)
        .into_iter()
        .find(|seed| *seed > address)
        .unwrap_or(u64::MAX)
}

/// Returns the end address for the seed or raw-image function starting at `start`.
///
/// The code stops at the next function start or free seed, or at the end of its executable memory,
/// whichever comes first. A raw image has no extents of its own. Its code can run past the decoded
/// end of a function, so the code of each function runs up to the next one.
fn code_end(program: &Program, start: u64) -> u64 {
    program
        .functions
        .iter()
        .map(|f| f.start)
        .chain(kirin_analysis::free_seeds(program))
        .filter(|next| *next > start)
        .min()
        .unwrap_or(u64::MAX)
        .min(program.mapped_end(start, true).unwrap_or(start))
}

/// Returns `true` if `address` is a seed outside every function and is not decoded yet.
pub(crate) fn undecoded_seed(program: &Program, address: u64) -> bool {
    program.seeds.contains_key(&address)
        && program.function_at(address).is_none()
        && !decoded_at(program, address)
}

/// Sets `isa` as the instruction set of the function at `start`.
///
/// A function whose mode is already set is left unchanged.
///
/// # Returns
///
/// Returns `true` if the mode of the function changed. Its blocks and instructions are then cleared
/// so that it is decoded again.
fn set_mode(program: &mut Program, start: u64, isa: &str) -> bool {
    let index = program.functions.partition_point(|f| f.start < start);
    let previous = kirin_analysis::isa::at(program, start);
    let Some(function) = program
        .functions
        .get_mut(index)
        .filter(|f| f.start == start)
    else {
        return false;
    };

    if function.isa.is_some() {
        return false;
    }

    function.isa = Some(isa.into());
    if previous.as_deref() == Some(isa) {
        return false;
    }

    function.blocks.clear();
    function.noreturn = false;
    let decoded_end = function.end;

    // The extent was found while decoding in the other mode, so only the next function limits it.
    let next = program
        .functions
        .get(index + 1)
        .map_or(u64::MAX, |f| f.start)
        .min(next_free_seed(program, start));
    let end = next
        .min(program.mapped_end(start, true).unwrap_or(decoded_end))
        .max(decoded_end);
    program.functions[index].end = end;
    program
        .instructions
        .retain(|i| i.address < start || i.address >= end);

    true
}

/// Sets the mode of functions found from ARM code pointers in data.
///
/// Code reads bit 0 as the Thumb flag. In an image that separates code from data, an even pointer
/// is read as ARM.
///
/// Returns the functions whose mode changed so that they are decoded again.
pub(crate) fn pointer_modes(program: &mut Program) -> Vec<u64> {
    use kirin_core::data::{DataType, Scalar};
    if !kirin_analysis::isa::modal(program) {
        return vec![];
    }

    let partitioned = program.regions.iter().any(|r| !r.executable);
    let modes: Vec<_> = program
        .data
        .iter()
        .filter(|d| d.kind == DataType::Scalar(Scalar::Pointer))
        .filter_map(|d| Scalar::Pointer.read(&d.bytes, program.layout))
        .filter_map(|value| match value & 1 {
            1 => Some((value & !1, "thumb")),
            _ if partitioned => Some((value, "arm")),
            _ => None,
        })
        .filter(|(start, _)| program.functions.starting_at(*start).is_some())
        .collect();

    modes
        .into_iter()
        .filter(|(start, isa)| set_mode(program, *start, isa))
        .map(|(start, _)| start)
        .collect()
}

/// Returns the start of the incomplete function at `address` that automatic decoding may decode.
///
/// # Errors
///
/// Returns an error in these cases:
///
/// - No incomplete function contains `address`.
/// - The user classified the start of the function as something other than code.
pub fn automatic_target(
    program: &Program,
    address: u64,
    ranges: &[crate::knowledge::ClassifiedRange],
) -> Result<u64, &'static str> {
    let start =
        undecoded_function(program, address).ok_or("No incomplete function at this location")?;
    if start_excluded(start, ranges) {
        return Err("The function's start is manually classified as something other than code");
    }
    Ok(start)
}

/// Returns `true` if the user classified `start` as something other than code.
///
/// Manual ranges inside a function do not stop it from being decoded, because user knowledge is
/// layered over the decoded result. Only a function start or seed that the user declared not to be
/// code is excluded.
pub(crate) fn start_excluded(start: u64, ranges: &[crate::knowledge::ClassifiedRange]) -> bool {
    ranges.iter().any(|entry| {
        entry.classification != crate::knowledge::Classification::Code
            && entry.range.contains(&start)
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn automatic_target_respects_manual_ranges_and_function_boundaries() {
        use crate::knowledge::{Classification, ClassifiedRange};
        let mut program = kirin_core::program::sample();
        assert!(automatic_target(&program, 0x1000, &[]).is_err());
        program.instructions.retain(|i| i.address != 0x1006);
        assert_eq!(automatic_target(&program, 0x1009, &[]), Ok(0x1000));
        assert!(automatic_target(&program, 0x2000, &[]).is_err());
        let end = program.function_at(0x1000).unwrap().end;
        let target = |range, classification| {
            automatic_target(
                &program,
                0x1009,
                &[ClassifiedRange {
                    range,
                    classification,
                }],
            )
        };

        // Only a start declared not to be code stops decoding.
        for range in [0x1000..0x1001, 0xff0..end + 1] {
            assert!(target(range.clone(), Classification::Undefined).is_err());
            assert_eq!(target(range, Classification::Code), Ok(0x1000));
        }

        for classification in [Classification::Code, Classification::Undefined] {
            for range in [0x1006..0x1007, 0xff0..0x1000, end..end + 1] {
                assert_eq!(
                    automatic_target(
                        &program,
                        0x1009,
                        &[ClassifiedRange {
                            range,
                            classification
                        }]
                    ),
                    Ok(0x1000)
                );
            }
        }
    }

    #[test]
    fn seeds_decode_as_their_functions_code_or_as_code_of_none() {
        let mut program = kirin_core::program::sample();
        program.instructions.clear();

        for function in &mut program.functions {
            function.blocks.clear();
        }

        let first = program.functions[0].clone();
        let inner = first.start + 2;
        let count = program.functions.len();

        // A seed inside an extent is decoded by its function, which is incomplete until the seed is
        // decoded.
        assert_eq!(seed_job(&mut program, inner, None), Some(first.start));
        program.seeds.insert(inner, None);
        assert!(!function_complete(&program, &program.functions[0]));
        assert_eq!(program.functions.len(), count, "no function is made");
        assert!(!undecoded_seed(&program, inner));

        // An existing function start changes only its mode, and only when a mode is chosen.
        assert_eq!(seed_job(&mut program, first.start, None), None);
        assert_eq!(
            seed_job(&mut program, first.start, Some("thumb")),
            Some(first.start)
        );
        assert_eq!(program.functions[0].isa.as_deref(), Some("thumb"));

        // A seed outside every function is its own job.
        let gap = (0x1000..0x1080)
            .find(|address| program.function_at(*address).is_none())
            .expect("a gap in .text");
        assert_eq!(seed_job(&mut program, gap, None), Some(gap));
        program.seeds.insert(gap, None);
        assert!(undecoded_seed(&program, gap));

        // A seed outside executable memory produces no job.
        assert_eq!(seed_job(&mut program, 0x10, None), None);
    }

    #[test]
    fn call_targets_split_engine_extents_and_switch_arm_modes() {
        use kirin_core::program::{Function, ReferenceKind};
        let mut program = kirin_core::program::sample();
        program.architecture = "ARM:LE:32:v8:default".into();
        let mut raw =
            kirin_core::raw_image::RawImage::whole_file(&program.architecture, "", 0x1000, 0x100);
        raw.isa = Some("arm".into());
        program.raw_image = Some(raw);
        program.functions = vec![
            Function {
                name: "sub_1000".into(),
                start: 0x1000,
                end: 0x1010,
                blocks: vec![],
                isa: Some("arm".into()),
                noreturn: false,
                name_source: Default::default(),
            },
            // The extent comes from a gap walk and spans two functions.
            Function {
                name: "sub_1040".into(),
                start: 0x1040,
                end: 0x1080,
                blocks: vec![],
                isa: None,
                noreturn: false,
                name_source: Default::default(),
            },
        ]
        .into();

        program.instructions.retain(|i| i.address < 0x1010);

        for (instruction, (mnemonic, target)) in program
            .instructions
            .iter_mut()
            .zip([("bl", 0x1040), ("blx", 0x1060)])
        {
            instruction.mnemonic = mnemonic.into();
            instruction.target = Some(target);
            instruction.reference_kind = ReferenceKind::Call;
        }

        let found = call_targets(&mut program);
        assert_eq!(found.added, [0x1060]);
        // The split function lost its tail, so it is decoded again.
        assert_eq!(found.changed, [0x1040]);
        let extents: Vec<_> = program
            .functions
            .iter()
            .map(|f| (f.start, f.end, f.isa.as_deref()))
            .collect();

        assert_eq!(
            extents,
            [
                (0x1000, 0x1010, Some("arm")),
                (0x1040, 0x1060, Some("arm")),
                (0x1060, 0x1080, Some("thumb")),
            ]
        );

        // Setting thumb on the function decoded as ARM clears it.
        program.functions[1].isa = None;
        program.functions[1].end = 0x1044;
        assert!(set_mode(&mut program, 0x1040, "thumb"));
        assert_eq!(program.functions[1].end, 0x1060);
        assert!(!set_mode(&mut program, 0x1040, "arm"));
    }

    #[test]
    fn coverage_checks_the_whole_function_not_just_its_entry() {
        let mut program = kirin_core::program::sample();
        assert_eq!(undecoded_function(&program, 0x1000), None);
        assert_eq!(undecoded_function(&program, 0x2000), None);
        program.instructions.retain(|i| i.address != 0x1006);
        assert_eq!(undecoded_function(&program, 0x1000), Some(0x1000));
        assert_eq!(undecoded_function(&program, 0x1009), Some(0x1000));
        assert_eq!(undecoded_function(&program, 0x1040), None);
    }
}
