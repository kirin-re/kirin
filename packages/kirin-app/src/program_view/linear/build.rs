//! Builds the linear listing of a program.
//!
//! The listing visits the memory regions in address order. Each region gets a heading row
//! unless an object crosses into it, and the objects inside it become rows. Bytes inside a
//! region that no object covers become unclassified rows, and runs of filler collapse into
//! padding.

use super::Listing;
use super::rows::{Fill, Row, Span, object_row};
use kirin_core::program::{AnalysisObject, Function, Program};

//
// MARK: Listing construction
//
/// Unclassified runs at least this long get a heading row.
const GAP_HEADING_BYTES: u64 = 32;

/// Filler runs of at least this many whole lines collapse.
const PADDING_LINES: u64 = 4;

/// Pushes the rows for the unclassified bytes in `start..end`.
///
/// A run of at least `GAP_HEADING_BYTES` gets a gap heading first.
fn push_unclassified(program: &Program, listing: &mut Listing, start: u64, end: u64) {
    if end - start >= GAP_HEADING_BYTES {
        listing.push(Span::Single(Row::Gap { start, end }));
    }
    let mut cursor = start;

    for (from, to, byte) in padding_runs(program, start, end) {
        if from > cursor {
            listing.push(Span::Undefined {
                start: cursor,
                length: from - cursor,
            });
        }
        listing.push(Span::Padding {
            start: from,
            end: to,
            fill: Fill::Byte(byte),
            expanded: false,
            code: None,
        });
        cursor = to;
    }

    if cursor < end {
        listing.push(Span::Undefined {
            start: cursor,
            length: end - cursor,
        });
    }
}

/// Returns the runs of filler lines in `start..end`, as `(start, end, byte)`.
///
/// A run is made of whole 16-byte lines that repeat one filler byte (00, ff, or cc). It covers
/// at least `PADDING_LINES` lines. Retained bytes are checked line by line. The zero-fill tail
/// of a block is known to be zero, so it is not read.
/// A run ends at bytes outside every memory block.
fn padding_runs(program: &Program, start: u64, end: u64) -> Vec<(u64, u64, u8)> {
    let mut runs = Vec::new();
    let (Some(first), last) = (start.checked_next_multiple_of(16), end & !15) else {
        return runs;
    };

    if last <= first || (last - first) / 16 < PADDING_LINES {
        return runs;
    }
    let mut current: Option<(u64, u8)> = None;
    let mut step = |runs: &mut Vec<_>, at: u64, filler: Option<u8>| {
        if let Some((from, byte)) = current
            && filler != Some(byte)
        {
            if (at - from) / 16 >= PADDING_LINES {
                runs.push((from, at, byte));
            }
            current = None;
        }
        if current.is_none() {
            current = filler.map(|byte| (at, byte));
        }
    };
    let line_filler = |line: &[u8]| {
        (matches!(line[0], 0x00 | 0xff | 0xcc) && line.iter().all(|b| *b == line[0]))
            .then_some(line[0])
    };
    let mut at = first;

    while at < last {
        let Some(block) = program
            .memory
            .iter()
            .find(|block| at >= block.start && at - block.start < block.length)
        else {
            step(&mut runs, at, None);
            let next = program
                .memory
                .iter()
                .map(|block| block.start)
                .filter(|start| *start > at)
                .min()
                .and_then(|start| start.checked_next_multiple_of(16));
            match next {
                Some(next) => at = next,
                None => break,
            }
            continue;
        };
        let block_end = block.start.saturating_add(block.length).min(last);
        let stored_end = block
            .start
            .saturating_add(block.bytes.len() as u64)
            .min(block_end);
        while at + 16 <= stored_end {
            let offset = (at - block.start) as usize;
            step(
                &mut runs,
                at,
                line_filler(&block.bytes[offset..offset + 16]),
            );
            at += 16;
        }
        let tail_end = block_end & !15;
        if at >= stored_end && tail_end > at {
            // In the zero fill, every whole line up to the end of the block is zero.
            step(&mut runs, at, Some(0));
            at = tail_end;
        } else if at < last {
            // A line that crosses retained bytes and zero fill, or two blocks, is read
            // with `program.read`.
            let filler = program.read(at..at + 16).as_deref().and_then(line_filler);
            step(&mut runs, at, filler);
            at += 16;
        }
    }
    step(&mut runs, at.min(last), None);

    runs
}

impl Listing {
    /// Builds the listing of `program` with its padding collapsed and its items expanded.
    ///
    /// # Errors
    ///
    /// Returns the error of [`Program::check`] if the program is invalid.
    pub fn new(program: &Program) -> Result<Self, &'static str> {
        program.check()?;
        let mut regions: Vec<_> = program.regions.iter().collect();
        regions.sort_by_key(|r| r.start);

        // Keeps the first function at each start address. The result is in address order. Objects
        // also arrive in address order, so a cursor finds each function heading without a search.
        let mut function_starts: Vec<(u64, &Function)> =
            program.functions.iter().map(|f| (f.start, f)).collect();
        function_starts.sort_by_key(|(start, _)| *start);
        function_starts.dedup_by_key(|(start, _)| *start);
        let starts_function = |address: u64| {
            function_starts
                .binary_search_by_key(&address, |(s, _)| *s)
                .is_ok()
        };
        let mut next_function = 0;

        // Branch targets, loader labels, and user names get a label row, unless a function
        // heading already names the address. This gathers the addresses that `has_label_row`
        // checks, once for the whole program.
        // Objects arrive in address order, so a cursor over the sorted labels finds whether each
        // instruction has a label without a lookup.
        let mut labeled: Vec<u64> = program
            .instructions
            .branch_targets()
            .iter()
            .copied()
            .chain(program.labels.keys().copied())
            .chain(program.user_labels.iter().copied())
            .filter(|address| !starts_function(*address))
            .collect();
        labeled.sort_unstable();
        labeled.dedup();
        let mut labels = labeled.into_iter().peekable();
        let mut has_label = |address: u64| {
            while labels.next_if(|label| *label < address).is_some() {}
            labels.next_if_eq(&address).is_some()
        };

        // Contiguous instructions share one run. A heading or data ends the run.
        let mut listing = Listing::empty();
        let code = &program.instructions;
        let mut objects = program.objects().peekable();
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

            // An object that extends into this region is already listed, so the region
            // heading would land in the middle of it. The heading is skipped in that case.
            if object_end <= region.start {
                listing.push(Span::Single(Row::Region {
                    start: region.start,
                    end,
                    name: region.name.clone(),
                    permissions: [
                        (region.readable, 'r'),
                        (region.writable, 'w'),
                        (region.executable, 'x'),
                    ]
                    .iter()
                    .map(|(set, flag)| if *set { *flag } else { '-' })
                    .collect(),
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
                let next = address + object.length();
                if address > cursor {
                    push_unclassified(program, &mut listing, cursor, address);
                }
                while function_starts
                    .get(next_function)
                    .is_some_and(|(start, _)| *start < address)
                {
                    next_function += 1;
                }
                if let Some((_, function)) = function_starts
                    .get(next_function)
                    .filter(|(start, _)| *start == address)
                {
                    listing.push(Span::Single(Row::Function {
                        address,
                        name: function.name.clone(),
                    }));
                }

                // Filler between functions collapses like unclassified padding.
                let outside = |address: u64| {
                    !starts_function(address) && program.functions.at(address).is_none()
                };
                let filler = |object: &AnalysisObject| matches!(object, AnalysisObject::Instruction(_, i) if i.filler);
                if filler(&object) && outside(address) {
                    let mut run = vec![object];
                    let mut run_end = next;

                    while let Some(following) = objects.peek()
                        && following.address() == run_end
                        && following.address() < end
                        && filler(following)
                        && outside(following.address())
                    {
                        let following = objects.next().unwrap();
                        run_end = following.address() + following.length();
                        run.push(following);
                    }
                    if run.len() >= 2 {
                        let mut mnemonics: Vec<String> = Vec::new();

                        for object in &run {
                            if let AnalysisObject::Instruction(_, i) = object {
                                let mnemonic = i.mnemonic.trim().to_ascii_lowercase();
                                if !mnemonics.contains(&mnemonic) {
                                    mnemonics.push(mnemonic);
                                }
                            }
                        }
                        listing.push(Span::Padding {
                            start: address,
                            end: run_end,
                            fill: Fill::Code {
                                mnemonic: mnemonics.join("/"),
                                count: run.len() as u64,
                            },
                            expanded: false,
                            code: Some(
                                run.into_iter()
                                    .map(|o| object_row(o, program.layout))
                                    .collect(),
                            ),
                        });
                    } else {
                        for object in run {
                            listing.push_object(object, code, program.layout, &program.types);
                        }
                    }
                    cursor = run_end;
                    object_end = run_end;
                    continue;
                }
                if matches!(object, AnalysisObject::Instruction(..)) && has_label(address) {
                    listing.push(Span::Single(Row::Label { address }));
                }
                listing.push_object(object, code, program.layout, &program.types);
                cursor = next;
                object_end = next;
            }
            if cursor < end {
                push_unclassified(program, &mut listing, cursor, end);
            }
            previous_end = Some(end);
        }

        Ok(listing)
    }
}
