//! Service for the `functions` extension API section.

use crate::extensions::session::{PAGE, Session};
use kirin_extension_protocol::functions::{Call, Return};
use std::ops::Range;

impl Session<'_> {
    pub(crate) fn answer_functions(&mut self, call: Call) -> Return {
        let functions = &self.program.functions;
        match call {
            Call::Functions { start, limit } => {
                let mut entry = functions
                    .starting_at(start)
                    .map(|function| function.start)
                    .or_else(|| functions.next_start(start));
                let mut page = Vec::new();
                while let Some(address) = entry
                    && page.len() < limit.min(PAGE) as usize
                {
                    let function = functions.starting_at(address).expect("a function start");
                    page.push(self.function(function));
                    entry = functions.next_start(address);
                }
                Return::Functions(page)
            }
            Call::FunctionAt(address) => Return::Function(
                self.program
                    .function_at(address)
                    .map(|function| self.function(function)),
            ),
            Call::FunctionBlocks(entry) => {
                let ranges = functions
                    .starting_at(entry)
                    .map(function_block_ranges)
                    .unwrap_or_default();
                Return::Blocks(ranges)
            }
        }
    }
}

/// Returns the sorted, non-overlapping address ranges belonging to `function`.
pub(crate) fn function_block_ranges(function: &kirin_core::program::Function) -> Vec<Range<u64>> {
    if function.blocks.is_empty() {
        return if function.end > function.start {
            vec![function.start..function.end]
        } else {
            Vec::new()
        };
    }
    let mut ranges: Vec<Range<u64>> = function
        .blocks
        .iter()
        .filter(|block| block.end > block.start)
        .map(|block| block.start..block.end)
        .collect();
    ranges.sort_by_key(|range| (range.start, range.end));
    let mut merged: Vec<Range<u64>> = Vec::with_capacity(ranges.len());
    for range in ranges {
        if let Some(last) = merged.last_mut()
            && range.start <= last.end
        {
            last.end = last.end.max(range.end);
        } else {
            merged.push(range);
        }
    }
    merged
}
