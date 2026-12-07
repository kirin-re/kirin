//! Recursive descent: the code reachable from each function start or seed
//! of a range, resuming where a linear pass stopped, and on raw images the
//! crawl that proposes functions in the gaps between them.

use super::{computed::jump_table, flow, free_seeds};
use crate::{Error, Result};
use kirin_core::program::{Instruction, Program, ReferenceKind};
use std::{
    collections::{BTreeMap, BTreeSet},
    ops::Range,
};

// Returns `true` for alignment filler between functions, which no function starts at.
fn padding(instruction: &Instruction) -> bool {
    filler(instruction) || instruction.bytes.iter().all(|byte| *byte == 0)
}

// Returns `true` for an instruction that only fills space.
//
// Zero words are not included because they are also data, such as a literal pool's.
fn filler(instruction: &Instruction) -> bool {
    let mnemonic = instruction.mnemonic.to_ascii_lowercase();
    mnemonic.starts_with("nop") || mnemonic == "int3" || mnemonic == "udf"
}

pub(super) struct Reach {
    pub(super) instructions: Vec<Instruction>,
    pub(super) flows: BTreeMap<u64, flow::Flow>,

    /// Functions whose flow is fully known, with the end of their reachable code.
    ///
    /// In an object, only functions followed by nothing but filler up to the end of their
    /// extent are listed.
    pub(super) extents: Vec<(u64, u64)>,
    pub(super) notes: Vec<String>,

    /// The decoded part of the range: functions from here on were deferred.
    pub(super) end: u64,

    /// Bytes reachable code reads or writes, start to end.
    pub(super) data: BTreeMap<u64, u64>,

    /// Functions known not to return.
    pub(super) noreturn: BTreeSet<u64>,

    /// Raw-image function starts that turned out to be inside another
    /// function's flow (`weak_starts`).
    pub(super) absorbed: BTreeSet<u64>,

    /// The instruction set each crawled function was accepted in.
    pub(super) crawled: BTreeMap<u64, Option<String>>,

    /// A crawl candidate the resume budget did not reach.
    pub(super) crawl_stop: Option<u64>,
}

// Returns the function starts of a raw image that only the gap walk of discovery proposed.
//
// A weak start still has its placeholder name `sub_<address>` and is none of the following:
//
// - The entry or a seed.
// - The target of a call or a loaded address.
// - A pointer held in data.
//
// Discovery starts a function after each return it walks past. Blocks laid out after
// the return of a function, such as cold paths or the rest of a predicated return, then
// read as functions of their own. Flow that falls or branches conditionally into a weak
// start continues the function, while a jump or a call still enters it.
fn weak_starts(program: &Program, linear: &[(Instruction, flow::Flow)]) -> BTreeSet<u64> {
    use kirin_core::data::{DataType, Scalar};
    if program.raw_image.is_none() {
        return BTreeSet::new();
    }
    let arm = program.arm32();

    // The entry and the user's seeds are starts by definition.
    let mut strong: BTreeSet<u64> = program
        .raw_entry()
        .into_iter()
        .chain(program.seeds.keys().copied())
        .map(|start| start & if arm { !1 } else { !0 })
        .collect();

    for instruction in program
        .instructions
        .iter()
        .chain(linear.iter().map(|(i, _)| i))
    {
        if instruction.reference_kind == ReferenceKind::Call
            && let Some(target) = instruction.target
        {
            strong.insert(target);
        }
        for reference in &instruction.memory_references {
            if reference.kind == ReferenceKind::Address {
                strong.insert(reference.address);
            }
        }
    }

    for (_, flow) in linear {
        if let flow::Flow::Call(target) = flow {
            strong.insert(*target);
        }
    }

    for item in &program.data {
        if item.kind == DataType::Scalar(Scalar::Pointer)
            && let Some(value) = Scalar::Pointer.read(&item.bytes, program.layout)
        {
            strong.insert(if arm { value & !1 } else { value });
        }
    }
    program
        .functions
        .iter()
        .filter(|f| f.name == format!("sub_{:x}", f.start) && !strong.contains(&f.start))
        .map(|f| f.start)
        .collect()
}

/// Follows recursive descent from each known function start in `range`, over linear
/// decodes.
///
/// Linear decoding reads embedded data such as literal pools and jump tables as
/// instructions, can fall out of step after it, and stops at the first byte it cannot
/// decode. Following flow keeps only what executes, and resumes where a reachable address
/// was not decoded. A function whose flow cannot be followed, because of a computed jump
/// or an undecodable reachable byte, keeps the linear decode of its extent instead.
/// Outside function extents, objects keep linear decoding. Raw images, whose extents come
/// from flow, keep only reachable code.
pub(super) fn descend(
    program: &Program,
    range: Range<u64>,
    linear: &[(Instruction, flow::Flow)],
    // `range.start` is a seed outside every function (`Decoding::Seed`).
    seed: bool,
    mut resume: impl FnMut(u64, Option<&str>) -> Result<Option<Vec<(Instruction, flow::Flow)>>>,
) -> Result<Reach> {
    // Decodes per instruction set: a function in another mode than the
    // linear pass's is read from its own resumed passes.
    let pass_isa = crate::decode::isa::at(program, range.start);
    let mut candidates: BTreeMap<Option<String>, BTreeMap<u64, (Instruction, flow::Flow)>> =
        BTreeMap::new();
    candidates.insert(
        pass_isa.clone(),
        linear
            .iter()
            .map(|(i, f)| (i.address, (i.clone(), f.clone())))
            .collect(),
    );
    let mut undecodable: BTreeSet<(Option<String>, u64)> = BTreeSet::new();
    let mut functions: Vec<_> = program
        .functions
        .iter()
        .filter(|f| range.contains(&f.start))
        .map(|f| {
            (
                f.start,
                f.end.min(range.end),
                crate::decode::isa::at(program, f.start),
            )
        })
        .collect();
    functions.sort_unstable();

    if functions.is_empty() {
        functions.push((range.start, range.end, pass_isa.clone()));
    }
    let weak = weak_starts(program, linear);

    // A raw image's extents are the engine's guesses or earlier flow, so each
    // function may reach up to the next one it cannot continue into; what it
    // does not reach is crawled.
    // The user's seeds are flow roots too: one inside a function's extent
    // is decoded as part of it. So are the entries other code jumps to
    // inside a function's unwind extent (`Program::inner_entries`).
    let roots: BTreeSet<u64> = program
        .seeds
        .keys()
        .chain(&program.inner_entries)
        .copied()
        .collect();

    if program.raw_image.is_some() {
        // Free seeds' code belongs to no function: none reaches past one.
        let starts: Vec<u64> = program
            .functions
            .iter()
            .map(|f| f.start)
            .filter(|s| !weak.contains(s))
            .chain(free_seeds(program))
            .collect();

        for (start, bound, _) in &mut functions {
            let next = starts
                .iter()
                .copied()
                .filter(|s| s > start)
                .min()
                .unwrap_or(u64::MAX);
            *bound = next.min(range.end).max(*bound);
        }
    }

    // Bytes reachable code reads or writes are data, even where flow seems to
    // fall into them, as after a call that does not return. Learning them can
    // change what is reachable, so descend again until they settle.
    let mut data: BTreeMap<u64, u64> = BTreeMap::new();
    let in_data = |data: &BTreeMap<u64, u64>, start: u64, end: u64| {
        data.range(..end)
            .next_back()
            .is_some_and(|(_, e)| *e > start)
    };

    // Linear instructions wholly inside `start..end`, so a fallback cannot
    // overlap the next function's entry.
    let linear_in = |start: u64, end: u64| {
        let first = linear.partition_point(|(i, _)| i.address < start);
        linear[first..]
            .iter()
            .take_while(move |(i, _)| i.address + i.bytes.len() as u64 <= end)
    };
    let mut rounds = 0;

    // Where the resume budget ran out; later functions are left for another job.
    let mut limit = range.end;
    let raw = program.raw_image.is_some();
    let strings: BTreeMap<u64, u64> = program
        .evidence
        .strings
        .iter()
        .map(|s| (s.address, s.address.saturating_add(s.length)))
        .collect();

    // Where decoding can go on after a function's reachable code: past
    // padding and data its code reads, at a decoded instruction no function
    // reached.
    let gap = |decoded: &BTreeMap<u64, (Instruction, flow::Flow)>,
               data: &BTreeMap<u64, u64>,
               kept: &BTreeMap<u64, Instruction>,
               mut cursor: u64,
               bound: u64| {
        while cursor < bound {
            if let Some((_, end)) = data.range(..=cursor).next_back()
                && *end > cursor
            {
                cursor = *end;
                continue;
            }
            if kept.contains_key(&cursor) {
                return None;
            }

            // Where this mode's pass stopped, another mode may go on.
            let Some((instruction, _)) = decoded.get(&cursor) else {
                return Some(cursor);
            };
            if !padding(instruction) {
                return Some(cursor);
            }
            cursor += instruction.bytes.len() as u64;
        }
        None
    };

    // Functions whose flow never returns; a call to one does not fall through.
    // What is learned here changes what other functions reach, so it joins
    // the rounds below.
    let mut noreturn: BTreeSet<u64> = program
        .functions
        .iter()
        .filter(|f| f.noreturn)
        .map(|f| f.start)
        .collect();

    // Function starts, and the targets of direct calls seen so far: flow
    // reaching one of these from another function enters a different
    // function, as after a call that does not return.
    let mut entries: BTreeSet<u64> = program
        .functions
        .iter()
        .map(|f| f.start)
        .filter(|s| !weak.contains(s))
        .collect();
    let mut crawled: BTreeMap<u64, Option<String>> = BTreeMap::new();
    let mut crawl_stop = None;
    let (mut kept, mut flows, mut extents, notes) = 'settle: loop {
        let mut learned = false;
        let mut kept: BTreeMap<u64, Instruction> = BTreeMap::new();
        let mut flows = BTreeMap::new();
        let mut extents = Vec::new();
        let mut notes = Vec::new();

        // Known functions, and after each the speculative ones a raw image's
        // gap crawl finds in the rest of its extent: engine extents there come
        // from a gap walk, not from objects, and often span several functions.
        let mut work: Vec<_> = functions
            .iter()
            .map(|(start, bound, isa)| (*start, *bound, isa.clone(), false))
            .collect();
        let mut index = 0;

        // Crawled starts already tried in the other ARM mode.
        // Candidates retried in the other mode, lifted from their own start.
        let mut fresh: BTreeSet<(Option<String>, u64)> = BTreeSet::new();

        while index < work.len() {
            let (start, bound, isa, speculative) = work[index].clone();
            index += 1;
            if start >= limit {
                break;
            }
            let decoded = candidates.entry(isa.clone()).or_default();
            let mut pending = vec![start];

            if !speculative && bound > start {
                pending.extend(roots.range(start + 1..bound));
            }
            let mut seen = BTreeSet::new();
            let mut crawl_resumes = 0;

            // Weak starts reached by a jump or after a call, and by flow
            // that continues into them.
            let mut entered = BTreeSet::new();
            let mut continued = BTreeSet::new();

            // Flow falls or branches conditionally into another function's
            // entry, which a crawled candidate's must not.
            let mut falls_into = false;

            // Reachable bytes did not decode, or the job ran out of budget.
            let mut missing = false;
            let mut indirect = false;

            // Flow leaves executable memory or falls off the extent's end,
            // which code does not do.
            let mut escaped = false;

            // A path returns, tail-calls or leaves by a computed jump.
            let mut returns = false;
            let mut tables = Vec::new();

            while let Some(address) = pending.pop() {
                let enters = entries.contains(&address)
                    || (weak.contains(&address)
                        && entered.contains(&address)
                        && !continued.contains(&address));
                if address != start && enters && (start..bound).contains(&address) {
                    falls_into |= continued.contains(&address);

                    // Entering another function: it returns for this one
                    // unless it is known not to.
                    returns |= !noreturn.contains(&address);
                    continue;
                }
                if address < start
                    || address >= bound
                    || in_data(&data, address, address + 1)
                    || !seen.insert(address)
                {
                    continue;
                }

                if !decoded.contains_key(&address) && !undecodable.contains(&(isa.clone(), address))
                {
                    // The crawl reads little beyond what is already decoded: a
                    // candidate's entry and two more windows its flow reaches,
                    // and a rejected candidate ends the crawl.
                    if speculative && address != start {
                        if crawl_resumes == 2 {
                            missing = true;
                            break;
                        }
                        crawl_resumes += 1;
                    }
                    let more = match resume(address, isa.as_deref()) {
                        Err(Error::Cancelled) => return Err(Error::Cancelled),
                        // A failed resume reads as bytes that do not decode here.
                        Err(_) => Some(vec![]),
                        Ok(more) => more,
                    };

                    match more {
                        Some(more) if more.first().is_some_and(|(i, _)| i.address == address) => {
                            // A retried candidate's own lift replaces what a
                            // run from elsewhere read past it.
                            let replace = fresh.contains(&(isa.clone(), address));

                            for (instruction, flow) in more {
                                if replace {
                                    decoded.insert(instruction.address, (instruction, flow));
                                } else {
                                    decoded
                                        .entry(instruction.address)
                                        .or_insert((instruction, flow));
                                }
                            }
                        }
                        Some(_) => {
                            undecodable.insert((isa.clone(), address));
                        }

                        // The first function always finishes, so every job progresses.
                        None if start == work[0].0 => {
                            missing = true;
                            break;
                        }
                        None => {
                            if speculative {
                                crawl_stop = Some(start);
                            }
                            limit = start;
                            break;
                        }
                    }
                }

                let Some((instruction, flow)) = decoded.get(&address) else {
                    missing = true;
                    break;
                };
                let next = address + instruction.bytes.len() as u64;
                let falls = match flow {
                    flow::Flow::Call(target) => !noreturn.contains(target),
                    flow::Flow::Next
                    | flow::Flow::Conditional(_)
                    | flow::Flow::ConditionalReturn => true,
                    _ => false,
                };

                match flow {
                    flow::Flow::Stop | flow::Flow::ConditionalReturn | flow::Flow::Indirect => {
                        returns = true
                    }
                    flow::Flow::Jump(target) | flow::Flow::Conditional(target)
                        if !(start..bound).contains(target) && !noreturn.contains(target) =>
                    {
                        returns = true
                    }
                    _ => {}
                }

                if falls && next >= bound {
                    escaped = true;
                }

                if let flow::Flow::Jump(target)
                | flow::Flow::Conditional(target)
                | flow::Flow::Call(target) = flow
                    && program.mapped_end(*target, true).is_none()
                {
                    escaped = true;
                }

                match flow {
                    flow::Flow::Stop => {}
                    flow::Flow::Jump(target) => {
                        entered.insert(*target);
                        pending.push(*target)
                    }
                    flow::Flow::Conditional(target) => {
                        continued.extend([*target, next]);
                        pending.extend([*target, next])
                    }
                    flow::Flow::Call(target) if !falls => {
                        entries.insert(*target);
                    }
                    flow::Flow::Call(target) => {
                        entries.insert(*target);
                        entered.insert(next);
                        pending.push(next)
                    }
                    flow::Flow::Next | flow::Flow::ConditionalReturn => {
                        continued.insert(next);
                        pending.push(next)
                    }
                    flow::Flow::Table(table) => {
                        continued.extend(table.targets.iter().copied());
                        pending.extend(table.targets.iter().copied());
                        tables.extend(table.bytes.iter().filter(|r| !r.is_empty()).cloned());
                    }

                    // Other paths still show how far the function reaches.
                    flow::Flow::Indirect => {
                        indirect = true;
                        if let Some(table) = jump_table(program, decoded, address, start..bound) {
                            pending.extend(table.targets);
                            tables.push(table.bytes);
                        }
                    }
                }
            }

            if start >= limit {
                break;
            }

            // A resolved table is data, though it sits among the code.
            for table in tables {
                let entry = data.entry(table.start).or_insert(table.end);
                *entry = (*entry).max(table.end);
            }

            // Two reachable readings of the same bytes cannot both be listed.
            let mut reached: Vec<_> = seen
                .iter()
                .filter_map(|a| decoded.get(a))
                .filter(|(i, _)| !in_data(&data, i.address, i.address + i.bytes.len() as u64))
                .collect();
            reached.sort_by_key(|(i, _)| i.address);
            let overlapping = reached
                .windows(2)
                .any(|pair| pair[0].0.address + pair[0].0.bytes.len() as u64 > pair[1].0.address);
            let end = reached
                .last()
                .map_or(start, |(i, _)| i.address + i.bytes.len() as u64);
            let accepted = if speculative {
                // A crawled function must read as one: every reachable byte
                // decoded, flow that stays in code and ends, nothing claimed,
                // and mostly not text. String scans also match short runs of
                // instruction bytes, so a few such matches do not count. The
                // first candidate that fails ends the crawl.
                let size: u64 = reached.iter().map(|(i, _)| i.bytes.len() as u64).sum();
                let text: u64 = reached
                    .iter()
                    .filter(|(i, _)| in_data(&strings, i.address, i.address + i.bytes.len() as u64))
                    .map(|(i, _)| i.bytes.len() as u64)
                    .sum();
                !missing
                    && !overlapping
                    && !escaped
                    && !falls_into
                    && !reached.is_empty()

                    // A computed jump that is nearly all there is reads as
                    // other bytes misread (a predicated write to the PC).
                    && !(indirect && reached.len() < 3)
                    && text * 2 < size
                    && reached.iter().all(|(i, _)| !kept.contains_key(&i.address))
            } else if seed {
                // A seed's code is what its flow reaches, however far that
                // is; the rest stays undecoded.
                if missing {
                    notes.push(format!(
                        "Code from 0x{start:x} reaches bytes that do not decode"
                    ));
                }
                !overlapping
            } else {
                // A raw image's computed jump bounds its function by the
                // other paths; an object's extent comes from its symbols.
                !missing && !overlapping && (!indirect || raw)
            };

            if accepted && !missing && !returns && noreturn.insert(start) {
                learned = true;
            }

            if accepted {
                extents.push((start, end));
                if speculative {
                    crawled.insert(start, isa.clone());
                }

                // Code a computed jump reaches is not known: read the span
                // linearly where that agrees with the reachable code.
                let filled: Vec<_> = if indirect {
                    let mut run = Vec::new();
                    let mut cursor = start;

                    while let Some((instruction, flow)) = decoded.get(&cursor)
                        && cursor < end
                    {
                        run.push((instruction, flow));
                        cursor += instruction.bytes.len() as u64;
                    }
                    let agrees = cursor >= end
                        && reached
                            .iter()
                            .all(|(i, _)| run.iter().any(|(r, _)| r.address == i.address));
                    if agrees {
                        run.into_iter()
                            .filter(|(i, _)| {
                                !kept.contains_key(&i.address)
                                    && !in_data(&data, i.address, i.address + i.bytes.len() as u64)
                            })
                            .collect()
                    } else {
                        reached.iter().map(|(i, f)| (i, f)).collect()
                    }
                } else {
                    reached.iter().map(|(i, f)| (i, f)).collect()
                };

                for (instruction, flow) in filled {
                    flows.insert(instruction.address, flow.clone());
                    kept.insert(instruction.address, instruction.clone());
                }
                if raw && let Some(next) = gap(decoded, &data, &kept, end, bound) {
                    // Where an image mixes instruction sets, the bytes
                    // suggest the next function's.
                    let mode = crate::decode::isa::guess_at(program, next, bound).or(isa.clone());
                    work.insert(index, (next, bound, mode, true));
                }
            } else if speculative
                && program.arm32()
                && let Some(retry) = [
                    Some(
                        match isa.as_deref() {
                            Some("thumb") => "arm",
                            _ => "thumb",
                        }
                        .to_owned(),
                    ),
                    isa.clone(),
                ]
                .into_iter()
                // ARM instructions are word-aligned: an ARM function cannot
                // start between words.
                .filter(|mode| mode.as_deref() != Some("arm") || start.is_multiple_of(4))
                .find(|mode| !fresh.contains(&(mode.clone(), start)))
            {
                // Mixed images put ARM and Thumb functions side by side, and
                // the bytes' guess reads across both: try the other mode
                // before the crawl ends, then this one again. What either
                // decoded here may come from a linear run that started
                // elsewhere and read on through code of the other mode,
                // where the engine's decode context can switch: lift the
                // candidate afresh from its own start.
                if let Some(stale) = candidates.get_mut(&retry) {
                    stale.remove(&start);
                }
                undecodable.remove(&(retry.clone(), start));
                fresh.insert((retry.clone(), start));
                work.insert(index, (start, bound, retry, true));
            } else if !speculative {
                if seen
                    .iter()
                    .any(|a| undecodable.contains(&(isa.clone(), *a)))
                {
                    notes.push(format!(
                        "Function at 0x{start:x} reaches bytes that do not decode; its extent is decoded linearly"
                    ));
                }
                if isa == pass_isa {
                    for (instruction, flow) in linear_in(start, bound) {
                        flows.insert(instruction.address, flow.clone());
                        kept.insert(instruction.address, instruction.clone());
                    }
                } else {
                    // The contiguous run its own passes decoded from the entry.
                    let mut cursor = start;

                    while let Some((instruction, flow)) = decoded.get(&cursor) {
                        let end = cursor + instruction.bytes.len() as u64;
                        if end > bound {
                            break;
                        }
                        flows.insert(cursor, flow.clone());
                        kept.insert(cursor, instruction.clone());
                        cursor = end;
                    }
                }
            }
        }

        for instruction in kept.values() {
            for reference in &instruction.memory_references {
                if matches!(reference.kind, ReferenceKind::Read | ReferenceKind::Write)
                    && reference.size > 0
                    && range.contains(&reference.address)
                {
                    let end = reference.address + u64::from(reference.size);
                    let entry = data.entry(reference.address).or_insert(end);
                    *entry = (*entry).max(end);
                }
            }
        }
        for instruction in kept.values() {
            if in_data(
                &data,
                instruction.address,
                instruction.address + instruction.bytes.len() as u64,
            ) {
                learned = true;
            }
        }
        rounds += 1;
        if !learned || rounds == 4 {
            break 'settle (kept, flows, extents, notes);
        }
    };

    // Objects keep linear code outside function extents; a seed's code is
    // only what it reaches.
    if program.raw_image.is_none() && !seed {
        let covered = |address: u64| program.function_at(address).is_some();

        // Alignment padding between a function's listed code and its symbol
        // extent's end, or more listed code, stays listed. Padding that runs
        // into bytes flow never reached would read as a missing successor.
        let ends: BTreeSet<u64> = program.functions.iter().map(|f| f.end).collect();
        let mut run: Vec<&(Instruction, flow::Flow)> = Vec::new();

        for entry in linear_in(range.start, limit) {
            let (instruction, flow) = entry;
            let address = instruction.address;
            if !covered(address) {
                flows.insert(address, flow.clone());
                kept.insert(address, instruction.clone());
                continue;
            }
            let follows = run.last().map_or_else(
                || {
                    kept.range(..address)
                        .next_back()
                        .is_some_and(|(a, i)| a + i.bytes.len() as u64 == address)
                },
                |(last, _)| last.address + last.bytes.len() as u64 == address,
            );

            if filler(instruction) && follows {
                run.push(entry);
                let end = address + instruction.bytes.len() as u64;
                if kept.contains_key(&end) || ends.contains(&end) {
                    for (instruction, flow) in run.drain(..) {
                        flows.insert(instruction.address, flow.clone());
                        kept.insert(instruction.address, instruction.clone());
                    }
                }
            } else {
                run.clear();
            }
        }
    }

    // An object's extent from the engine runs to the next entry, so it ends at
    // the flow only where filler alone follows the reachable code. Anything
    // else there, such as a literal pool or a jump table, stays in the function.
    if program.raw_image.is_none() {
        extents.retain(|(start, end)| {
            let Some(function) = program.functions.starting_at(*start) else {
                return false;
            };
            let mut cursor = *end;

            while cursor < function.end
                && let Some(instruction) = kept.get(&cursor).filter(|i| filler(i))
            {
                cursor += instruction.bytes.len() as u64;
            }
            cursor == function.end
        });
    }

    // Keep the first of any overlapping readings, so the listing stays valid.
    let mut instructions: Vec<Instruction> = Vec::with_capacity(kept.len());

    for (_, instruction) in kept {
        if instructions
            .last()
            .is_some_and(|last| last.address + last.bytes.len() as u64 > instruction.address)
        {
            flows.remove(&instruction.address);
            continue;
        }
        instructions.push(instruction);
    }

    // A weak start inside another function's reachable code is part of it.
    let absorbed: BTreeSet<u64> = weak
        .iter()
        .copied()
        .filter(|s| extents.iter().any(|(a, e)| a < s && s < e))
        .collect();
    let extents = extents
        .into_iter()
        .filter(|(start, _)| !absorbed.contains(start))
        .collect();
    Ok(Reach {
        instructions,
        flows,
        extents,
        notes,
        end: limit,
        data,
        noreturn,
        absorbed,
        crawled,
        // Past the stop, nothing was decoded; only a candidate the budget cut
        // short leaves its gap to read.
        crawl_stop: crawl_stop.filter(|stop| *stop >= limit),
    })
}

/// Returns the instructions of a linear pass reachable from `start`, merged into ranges.
pub(super) fn reachable(linear: &[(Instruction, flow::Flow)], start: u64) -> Vec<Range<u64>> {
    use flow::Flow;
    let at: BTreeMap<u64, usize> = linear
        .iter()
        .enumerate()
        .map(|(index, (instruction, _))| (instruction.address, index))
        .collect();
    let mut seen = BTreeSet::new();
    let mut work = vec![start];

    while let Some(address) = work.pop() {
        let Some(&index) = at.get(&address) else {
            continue;
        };
        if !seen.insert(index) {
            continue;
        }
        let (instruction, flow) = &linear[index];
        let next = address + instruction.bytes.len() as u64;

        match *flow {
            Flow::Next | Flow::Call(_) | Flow::ConditionalReturn => work.push(next),
            Flow::Jump(target) => work.push(target),
            Flow::Conditional(target) => work.extend([target, next]),
            Flow::Table(ref table) => work.extend(table.targets.iter().copied()),
            Flow::Stop | Flow::Indirect => {}
        }
    }
    let mut ranges: Vec<Range<u64>> = Vec::new();

    for index in seen {
        let instruction = &linear[index].0;
        let range = instruction.address..instruction.address + instruction.bytes.len() as u64;

        match ranges.last_mut() {
            Some(last) if last.end == range.start => last.end = range.end,
            _ => ranges.push(range),
        }
    }
    ranges
}

#[cfg(test)]
mod tests {
    use super::*;
    use kirin_core::program::MemoryReference;
    #[test]
    fn reachable_code_follows_fallthrough_and_jumps_but_not_past_stops() {
        use flow::Flow;
        let at = |address: u64, flow: Flow| {
            (
                Instruction {
                    address,
                    bytes: vec![0; 2].into(),
                    mnemonic: "op".into(),
                    operands: "".into(),
                    target: None,
                    reference_kind: ReferenceKind::Unknown,
                    memory_references: Default::default(),
                },
                flow,
            )
        };

        // 0: cond -> 8; 2: next; 4: stop; 6: unreachable; 8: call; 10: jump -> 2.
        let linear = [
            at(0, Flow::Conditional(8)),
            at(2, Flow::Next),
            at(4, Flow::Stop),
            at(6, Flow::Next),
            at(8, Flow::Call(0x100)),
            at(10, Flow::Jump(2)),
            at(12, Flow::Next),
        ];
        assert_eq!(reachable(&linear, 0), vec![0..6, 8..12]);

        // 10 jumps back to 2, which runs to the stop at 4.
        assert_eq!(reachable(&linear, 6), vec![2..12]);
        assert!(reachable(&linear, 1).is_empty());
    }

    #[test]
    fn raw_descent_crawls_gaps_infers_noreturn_and_reads_offset_tables() {
        use flow::Flow::*;
        let mut program = kirin_core::program::sample();
        program.raw_image = Some(kirin_core::raw_image::RawImage::whole_file(
            "x86:LE:64:default:gcc",
            "",
            0x1000,
            0x100,
        ));
        program.analysis = Some(kirin_core::analysis::AnalysisOptions {
            entry: Some(0x1000),
            ..Default::default()
        });

        // The engine's extent runs over the whole region.
        program.functions = vec![kirin_core::program::Function {
            name: "start".into(),
            start: 0x1000,
            end: 0x1080,
            blocks: vec![],
            isa: None,
            noreturn: false,
            name_source: Default::default(),
        }]
        .into();
        let instruction = |address, mnemonic: &str| Instruction {
            address,
            bytes: vec![1; 4].into(),
            mnemonic: mnemonic.into(),
            operands: "".into(),
            target: None,
            reference_kind: ReferenceKind::Unknown,
            memory_references: Default::default(),
        };
        let flows = BTreeMap::from([
            // Calls 0x1018 and returns, then alignment padding.
            (0x1004, Call(0x1018)),
            (0x1008, Stop),
            // Spins forever, so it does not return.
            (0x1010, Jump(0x1010)),
            // Calls it, so does not return either: 0x1018 is not its code.
            (0x1014, Call(0x1010)),
            (0x1018, Stop),
        ]);

        // From 0x101c, bytes that decode but run off the region's end.
        let linear: Vec<_> = (0x1000..0x1080)
            .step_by(4)
            .map(|a| {
                let mnemonic = if a == 0x100c { "nop" } else { "op" };
                (
                    instruction(a, mnemonic),
                    flows.get(&a).cloned().unwrap_or(Next),
                )
            })
            .collect();
        let none = |_, _: Option<&str>| -> Result<Option<Vec<_>>> { Ok(Some(vec![])) };
        let reach = descend(&program, 0x1000..0x1080, &linear, false, none).unwrap();
        assert_eq!(
            reach.extents,
            [
                (0x1000, 0x100c),
                (0x1010, 0x1014),
                (0x1014, 0x1018),
                (0x1018, 0x101c)
            ]
        );
        assert_eq!(reach.noreturn, BTreeSet::from([0x1010, 0x1014]));
        assert!(reach.instructions.iter().all(|i| i.address < 0x101c));

        // A halfword offset table right after a computed jump: its targets
        // are code of the same function, and the table is data.
        let mut flows = BTreeMap::from([(0x1000, Indirect), (0x100c, Stop), (0x1010, Stop)]);
        flows.insert(0x1014, Stop);
        let mut linear: Vec<_> = (0x1000..0x1080)
            .step_by(4)
            .map(|a| (instruction(a, "op"), flows.get(&a).cloned().unwrap_or(Next)))
            .collect();
        linear[0].0.memory_references.push(MemoryReference {
            address: 0x1004,
            kind: ReferenceKind::Read,
            size: 2,
        });
        program.memory = vec![kirin_core::program::MemoryBlock {
            start: 0x1000,
            length: 0x80,
            file_offset: 0,
            source: None,
            // Entries 4 and 6: 0x1004 + 2 * entry.
            bytes: [vec![0; 4], vec![4, 0, 6, 0], vec![0; 0x78]]
                .concat()
                .into(),
        }];
        let reach = descend(&program, 0x1000..0x1080, &linear, false, none).unwrap();
        assert_eq!(reach.extents[0], (0x1000, 0x1014));
        assert!(reach.data.contains_key(&0x1004));
        assert!(!reach.instructions.iter().any(|i| i.address == 0x1004));
    }

    #[test]
    fn descent_keeps_reachable_code_resumes_and_falls_back_to_linear() {
        use flow::Flow::*;
        let mut program = kirin_core::program::sample();
        program.functions = vec![kirin_core::program::Function {
            name: "start".into(),
            start: 0x1000,
            end: 0x1040,
            blocks: vec![],
            isa: None,
            noreturn: false,
            name_source: Default::default(),
        }]
        .into();
        let instruction = |address| Instruction {
            address,
            bytes: vec![0; 4].into(),
            mnemonic: "op".into(),
            operands: "".into(),
            target: None,
            reference_kind: ReferenceKind::Unknown,
            memory_references: Default::default(),
        };

        // A loop that skips one instruction and ends in a self-jump at 0x100c;
        // the rest of the extent is data a linear pass misreads.
        let flows = BTreeMap::from([
            (0x1000, Conditional(0x1008)),
            (0x1004, Call(0x2000)),
            (0x1008, Next),
            (0x100c, Jump(0x100c)),
            (0x1010, Indirect),
        ]);
        let linear = |flows: &BTreeMap<u64, flow::Flow>| -> Vec<_> {
            (0x1000..0x1040)
                .step_by(4)
                .map(|a| (instruction(a), flows.get(&a).cloned().unwrap_or(Next)))
                .collect()
        };
        let addresses = |reach: &Reach| {
            reach
                .instructions
                .iter()
                .map(|i| i.address)
                .collect::<Vec<_>>()
        };
        let none = |_, _: Option<&str>| -> Result<Option<Vec<_>>> { panic!("nothing to resume") };
        let reach = descend(&program, 0x1000..0x1040, &linear(&flows), false, none).unwrap();
        assert_eq!(addresses(&reach), [0x1000, 0x1004, 0x1008, 0x100c]);

        // Data after the reachable code stays in the function. Filler alone ends the
        // function at its flow, and stays listed outside it.
        assert!(reach.extents.is_empty());
        let padded: Vec<_> = linear(&flows)
            .into_iter()
            .map(|(mut instruction, flow)| {
                if instruction.address >= 0x1010 {
                    instruction.mnemonic = "nop".into();
                }
                (instruction, flow)
            })
            .collect();
        let reach = descend(&program, 0x1000..0x1040, &padded, false, none).unwrap();
        assert_eq!(reach.extents, [(0x1000, 0x1010)]);
        assert_eq!(reach.instructions.len(), 16);

        // A linear pass that stopped early resumes at the reachable address.
        let all = linear(&flows);
        let mut resumed = vec![];
        let reach = descend(&program, 0x1000..0x1040, &all[..2], false, |address, _| {
            resumed.push(address);
            Ok(Some(
                all.iter()
                    .filter(|(i, _)| i.address >= address)
                    .cloned()
                    .collect(),
            ))
        })
        .unwrap();
        assert_eq!(resumed, [0x1008]);
        assert_eq!(addresses(&reach), [0x1000, 0x1004, 0x1008, 0x100c]);

        // Unknown successors keep the linear extent.
        {
            let mut flows = flows.clone();
            flows.insert(0x1008, Indirect);
            let reach = descend(&program, 0x1000..0x1040, &linear(&flows), false, none).unwrap();
            assert_eq!(reach.instructions.len(), 16);
            assert!(reach.extents.is_empty());
        }

        // So does a jump into an instruction that cannot also be listed.
        let mut into = flows.clone();
        into.insert(0x100c, Jump(0x1002));
        let reach = descend(
            &program,
            0x1000..0x1040,
            &linear(&into),
            false,
            |address, _| Ok(Some(vec![(instruction(address), Stop)])),
        )
        .unwrap();
        assert!(reach.extents.is_empty());
        assert_eq!(reach.instructions.len(), 16);
        let reach = descend(&program, 0x1000..0x1040, &linear(&into), false, |_, _| {
            Ok(Some(vec![]))
        })
        .unwrap();
        assert!(reach.extents.is_empty() && !reach.notes.is_empty());
    }
}
