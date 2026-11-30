//! Incremental analysis runs off the UI thread and publishes immutable view data.
pub mod background;
use crate::program_view::ProgramView;
use kirin_domain::program::Program;
use std::path::Path;

pub fn undecoded_function(program: &Program, address: u64) -> Option<u64> {
    let function = program.function_at(address)?;
    (!function_complete(program, function)).then_some(function.start)
}
/// Decoded through its extent, or through all of its reachable code: blocks
/// exist only when every successor inside the function was decoded, which
/// leaves embedded data such as literal pools undecoded. A seed inside its
/// extent must be decoded too, as part of it.
fn function_complete(program: &Program, function: &kirin_domain::program::Function) -> bool {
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
/// An instruction starts at, or holds, `address`.
fn decoded_at(program: &Program, address: u64) -> bool {
    let next = program
        .instructions
        .partition_point(|i| i.address <= address);
    program.instructions[..next]
        .last()
        .is_some_and(|i| address < i.address.saturating_add(i.bytes.len() as u64))
}
/// A data item overlaps `range`. Items are sorted and do not overlap, so
/// only those starting inside it and the one before it can.
pub(crate) fn data_overlaps(program: &Program, range: std::ops::Range<u64>) -> bool {
    let index = program.data.partition_point(|d| d.address < range.end);
    program.data[..index]
        .last()
        .is_some_and(|d| d.address.saturating_add(d.bytes.len() as u64) > range.start)
}
/// Instructions tile `range` without a gap.
fn covered(program: &Program, range: std::ops::Range<u64>) -> bool {
    let mut cursor = range.start;
    let first = program
        .instructions
        .partition_point(|i| i.address < range.start);
    for instruction in &program.instructions[first..] {
        if instruction.address >= range.end {
            break;
        }
        if instruction.address != cursor {
            return false;
        }
        cursor = instruction
            .address
            .saturating_add(instruction.bytes.len() as u64);
    }
    cursor == range.end
}
/// Inside an executable region, and between the first known function start
/// and the last known function end there. Data commonly follows code in one
/// executable region of a raw image; an odd byte pointer to a string must not
/// read as a Thumb function there.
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
/// Code addresses held in pointer data, outside every known function, for
/// discovery to treat as entries. Raw images only: objects carry symbols and
/// relocations that discovery already reads. ARM pointers with the Thumb bit
/// are code by construction and keep it, which selects Thumb. Other words count
/// only when the image separates executable regions from data, since in a
/// single executable region a pointer to a string would look like code too.
pub(crate) fn pointer_seeds(program: &Program) -> Vec<u64> {
    use kirin_domain::data::{DataType, Scalar};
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
    for item in &program.data {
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
/// Functions found at the targets of decoded direct calls, which discovery
/// may not have followed: on most targets Kuna follows calls only in its raw
/// loader, and its object discovery fills gaps with extents that run across
/// several functions. A target splits a function the engine named
/// (`sub_<address>`, or any function of a raw image) when that function's
/// decoded flow does not already reach it. On targets with several
/// instruction sets the call decides the callee's mode; a function decoded in
/// another mode is cleared and returned among the changed functions to decode
/// again.
pub(crate) struct CallTargets {
    pub added: Vec<u64>,
    pub changed: Vec<u64>,
}
pub(crate) fn call_targets(program: &mut Program) -> CallTargets {
    use kirin_domain::program::{Function, ReferenceKind};
    let mut targets = std::collections::BTreeMap::new();
    for instruction in &program.instructions {
        if instruction.reference_kind != ReferenceKind::Call {
            continue;
        }
        let Some(target) = instruction.target else {
            continue;
        };
        let isa = kirin_kuna::isa::call_target(program, instruction);
        targets.entry(target).or_insert(isa);
    }
    let mut result = CallTargets {
        added: vec![],
        changed: vec![],
    };
    let raw = program.raw_image.is_some();
    for (target, isa) in targets {
        // A raw image's code may sit in its first page (firmware based at
        // zero); elsewhere a call there is to an unresolved null.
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
        // Inside an instruction: the call reads other bytes than the listing.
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
                if !(raw || named) || reached {
                    continue;
                }
                function.end
            }
            // Up to the next function, or code a seed owns.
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
/// What decodes the user's seed at `start`, to queue: the function whose
/// extent holds it, which decodes it as its own code, or else the seed
/// itself, whose code belongs to no function. A chosen instruction set
/// changes the mode of a function starting there. Nothing when it is
/// decoded already or outside executable memory.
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
/// The first seed after `address` outside every function, whose code no
/// function's extent may take.
fn next_free_seed(program: &Program, address: u64) -> u64 {
    kirin_kuna::free_seeds(program)
        .into_iter()
        .find(|seed| *seed > address)
        .unwrap_or(u64::MAX)
}
/// Where a seed's code may reach: the next function start or free seed,
/// the end of its executable memory, at most 64 KiB on.
pub(crate) fn seed_end(program: &Program, start: u64) -> u64 {
    program
        .functions
        .iter()
        .map(|f| f.start)
        .chain(kirin_kuna::free_seeds(program))
        .filter(|next| *next > start)
        .min()
        .unwrap_or(u64::MAX)
        .min(program.mapped_end(start, true).unwrap_or(start))
        .min(start.saturating_add(64 * 1024))
}
/// A seed outside every function whose code is not decoded yet.
pub(crate) fn undecoded_seed(program: &Program, address: u64) -> bool {
    program.seeds.contains_key(&address)
        && program.function_at(address).is_none()
        && !decoded_at(program, address)
}
/// Raw-image functions that are really part of the function before them.
/// Discovery starts a function after each return it walks past, so a block
/// laid out after its function's return (a cold path, switch cases) reads
/// as a function of its own. One is absorbed when the function before it
/// branches conditionally to its start and nothing else marks it as an
/// entry: no call, no pointer in data, no address loaded in code, not the
/// image's entry. Returns the starts of the functions that grew, which
/// must be decoded again.
pub(crate) fn absorb_branch_targets(program: &mut Program) -> Vec<u64> {
    use kirin_domain::data::{DataType, Scalar};
    use kirin_domain::program::ReferenceKind;
    let Some(raw) = program.raw_image.as_ref() else {
        return vec![];
    };
    let mut entries: std::collections::BTreeSet<u64> = raw
        .entry
        .into_iter()
        .chain(program.seeds.keys().copied())
        .collect();
    for instruction in &program.instructions {
        if instruction.reference_kind == ReferenceKind::Call
            && let Some(target) = instruction.target
        {
            entries.insert(target);
        }
        for reference in &instruction.memory_references {
            if reference.kind == ReferenceKind::Address {
                entries.insert(reference.address);
            }
        }
    }
    let arm = program.arm32();
    for item in &program.data {
        if item.kind == DataType::Scalar(Scalar::Pointer)
            && let Some(value) = Scalar::Pointer.read(&item.bytes, program.layout)
        {
            entries.insert(if arm { value & !1 } else { value });
        }
    }
    let mut grown = Vec::new();
    let mut index = 1;
    while index < program.functions.len() {
        let (before, after) = program.functions.split_at(index);
        let (previous, function) = (&before[index - 1], &after[0]);
        let absorbed = !entries.contains(&function.start)
            && function.name == format!("sub_{:x}", function.start)
            && previous.isa == function.isa
            && {
                let first = program
                    .instructions
                    .partition_point(|i| i.address < previous.start);
                let last = program
                    .instructions
                    .partition_point(|i| i.address < previous.end);
                program.instructions[first..last].iter().any(|i| {
                    i.reference_kind == ReferenceKind::ConditionalBranch
                        && i.target == Some(function.start)
                })
            };
        if absorbed {
            let end = function.end;
            program.functions.remove(index);
            let previous = &mut program.functions[index - 1];
            previous.end = previous.end.max(end);
            previous.blocks.clear();
            previous.noreturn = false;
            if grown.last() != Some(&previous.start) {
                grown.push(previous.start);
            }
            // The grown function may reach the next one too.
            continue;
        }
        index += 1;
    }
    if !grown.is_empty() {
        program.revision += 1;
    }
    grown
}
/// Records evidence of the function at `start`'s instruction set, unless
/// earlier evidence decided it. Returns whether it was decoded in another
/// mode: then its decoded instructions are cleared to decode again.
fn set_mode(program: &mut Program, start: u64, isa: &str) -> bool {
    let index = program.functions.partition_point(|f| f.start < start);
    let previous = kirin_kuna::isa::at(program, start);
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
    // The other mode's reading set the extent; the next function bounds it.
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
/// Functions whose mode ARM code pointers decide: bit 0 selects Thumb, and in
/// an image that separates code from data an even pointer is ARM code.
/// Returns those decoded in the other mode, cleared to decode again.
pub(crate) fn pointer_modes(program: &mut Program) -> Vec<u64> {
    use kirin_domain::data::{DataType, Scalar};
    if !kirin_kuna::isa::modal(program) {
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
/// Automatic decoding must not overwrite any explicit classification in a function.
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

/// Manual ranges inside a function do not stop it from being decoded:
/// composition clears and re-applies them over the result. Only a start the
/// user declared not to be code (a function's, or a seed) is excluded.
pub(crate) fn start_excluded(start: u64, ranges: &[crate::knowledge::ClassifiedRange]) -> bool {
    ranges.iter().any(|entry| {
        entry.classification != crate::knowledge::Classification::Code
            && entry.range.contains(&start)
    })
}

#[derive(Clone, Default)]
pub struct DecodeRequest {
    cancellation: kirin_kuna::Cancellation,
}
impl DecodeRequest {
    pub fn cancel(&self) {
        self.cancellation.cancel();
    }
    pub fn run(
        &self,
        source: &Path,
        program: &Program,
        function: u64,
    ) -> Result<(ProgramView, Vec<String>), String> {
        let (program, mut notes) = kirin_kuna::Kuna::discover()
            .decode_function(source, program, function, &self.cancellation)
            .map_err(|e| e.to_string())?;
        if self.cancellation.is_cancelled() {
            return Err("Decoding cancelled".into());
        }
        match crate::open::restore(&program.image) {
            Ok(mut opened) => {
                opened.program = program.clone();
                for note in &notes {
                    if !opened.notes.contains(note) {
                        opened.notes.push(note.clone());
                    }
                }
                if let Err(error) = crate::open::save_cache(&opened) {
                    notes.push(format!(
                        "Updated analysis cache could not be saved: {error}"
                    ));
                }
            }
            Err(error) => {
                notes.push(format!(
                    "Decoded instructions are available for this session, but could not be cached: {error}"
                ));
            }
        }
        Ok((ProgramView::new(program).map_err(str::to_owned)?, notes))
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn automatic_target_respects_manual_ranges_and_function_boundaries() {
        use crate::knowledge::{Classification, ClassifiedRange};
        let mut program = kirin_domain::program::sample();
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
        let mut program = kirin_domain::program::sample();
        program.instructions.clear();
        for function in &mut program.functions {
            function.blocks.clear();
        }
        let first = program.functions[0].clone();
        let inner = first.start + 2;
        let count = program.functions.len();
        // Inside an extent: its function decodes it, and is incomplete until
        // it has.
        assert_eq!(seed_job(&mut program, inner, None), Some(first.start));
        program.seeds.insert(inner, None);
        assert!(!function_complete(&program, &program.functions[0]));
        assert_eq!(program.functions.len(), count, "no function is made");
        assert!(!undecoded_seed(&program, inner));
        // An existing start only changes its mode when one is chosen.
        assert_eq!(seed_job(&mut program, first.start, None), None);
        assert_eq!(
            seed_job(&mut program, first.start, Some("thumb")),
            Some(first.start)
        );
        assert_eq!(program.functions[0].isa.as_deref(), Some("thumb"));
        // Outside every function: the seed is its own job.
        let gap = (0x1000..0x1080)
            .find(|address| program.function_at(*address).is_none())
            .expect("a gap in .text");
        assert_eq!(seed_job(&mut program, gap, None), Some(gap));
        program.seeds.insert(gap, None);
        assert!(undecoded_seed(&program, gap));
        // Outside executable memory: nothing.
        assert_eq!(seed_job(&mut program, 0x10, None), None);
    }
    #[test]
    fn call_targets_split_engine_extents_and_switch_arm_modes() {
        use kirin_domain::program::{Function, ReferenceKind};
        let mut program = kirin_domain::program::sample();
        program.architecture = "ARM:LE:32:v8:default".into();
        program.raw_image = Some(kirin_domain::raw_image::RawImage {
            target: program.architecture.clone(),
            isa: Some("arm".into()),
            base: 0x1000,
            entry: Some(0x1000),
            block_name: "image".into(),
            writable: false,
            source_identity: String::new(),
            regions: vec![],
        });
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
            // A gap walk's extent over two functions.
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
        assert!(found.changed.is_empty());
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
        // Evidence of the other mode clears a function decoded in the first.
        program.functions[1].isa = None;
        program.functions[1].end = 0x1044;
        assert!(set_mode(&mut program, 0x1040, "thumb"));
        assert_eq!(program.functions[1].end, 0x1060);
        assert!(!set_mode(&mut program, 0x1040, "arm"));
    }

    #[test]
    fn coverage_checks_the_whole_function_not_just_its_entry() {
        let mut program = kirin_domain::program::sample();
        assert_eq!(undecoded_function(&program, 0x1000), None);
        assert_eq!(undecoded_function(&program, 0x2000), None);
        program.instructions.retain(|i| i.address != 0x1006);
        assert_eq!(undecoded_function(&program, 0x1000), Some(0x1000));
        assert_eq!(undecoded_function(&program, 0x1009), Some(0x1000));
        assert_eq!(undecoded_function(&program, 0x1040), None);
    }
}
