//! Decoding windows: one linear lift of a range on a decode server, converted to
//! instructions.

use super::{
    convert::convert_instructions,
    flow,
    pcode::{self, Listing},
};
use crate::{
    Cancellation, Engine, Error, Result,
    engine::{process, server},
};
use kirin_core::program::{Instruction, Program};
use kirin_engine_protocol::{Answer, Input, Lift, Purpose, Request};
use std::{collections::BTreeSet, ops::Range, time::Duration};

impl Engine {
    /// Returns the decode server that reads the code of `program` through `input` in mode
    /// `isa`.
    pub(crate) fn decoder(
        &self,
        program: &Program,
        input: &Input,
        isa: Option<&str>,
    ) -> server::Key {
        let mut input = input.clone();
        super::isa::without_discovery(program, &mut input);
        if let Some(isa) = isa {
            input.isa = Some(isa.to_owned());
        }
        server::Key {
            image: program.image.clone(),
            executable: self.executable.clone(),
            input,
            purpose: Purpose::Decode,
        }
    }

    /// Runs one linear decode from `range.start` on `decoder`, stopping where the engine
    /// stops.
    pub(super) fn linear(
        &self,
        decoder: &server::Key,
        program: &Program,
        range: Range<u64>,
        cancel: &Cancellation,
        verified: bool,
        notes: &mut Vec<String>,
    ) -> Result<Linear> {
        self.linear_window(decoder, program, range, cancel, verified, notes, false)
            .map(|(decoded, _)| decoded)
    }

    /// Decodes linearly like `linear` and also returns the window it read.
    ///
    /// If `past` is true (walked decoding), the engine also lifts past the bytes where the
    /// decode stopped (see `Window::serve`).
    #[allow(clippy::too_many_arguments)]
    pub(super) fn linear_window(
        &self,
        decoder: &server::Key,
        program: &Program,
        requested: Range<u64>,
        cancel: &Cancellation,
        verified: bool,
        notes: &mut Vec<String>,
        past: bool,
    ) -> Result<(Linear, Window)> {
        let range = format!("0x{:x}-0x{:x}", requested.start, requested.end);
        // Once the session verified its input, this is background work, bounded to two
        // seconds before it runs again with the foreground limit.
        let listing = lift(decoder, requested.clone(), past, cancel, verified)?;
        let window = convert_window(listing, program, requested.clone());
        notes.extend(window.notes.iter().cloned());

        if let Some((address, message)) = &window.error {
            notes.push(format!(
                "Decoding {range} stopped at 0x{address:x}: {message}"
            ));
        }

        if window.truncated {
            notes.push(format!("Decoding {range} is incomplete"));
        }
        let decoded = window.decoded.clone().map_err(Error::Protocol)?;
        Ok((self.unbundle(decoder, program, decoded, cancel)?, window))
    }
}

//
// MARK: Windows
//
/// Instructions and flow operations produced by a linear decode.
type Linear = Vec<(Instruction, flow::Flow)>;

/// Returns `true` if flow decoding of `program` may reuse the part of a window lifted past
/// undecodable bytes (see `Window::serve`).
///
/// This is false on 32-bit ARM. A run there carries context from one instruction to the
/// next, such as the mode and the conditions of an IT block. A resume served from an
/// earlier window can therefore differ from a run that starts at the resume address.
pub(super) fn lifts_past(program: &Program) -> bool {
    !program.arm32()
}

/// A decoding window as analysis reads it: the engine's listing converted
/// to instructions and their flow.
pub(crate) struct Window {
    notes: Vec<String>,

    /// Where and why the engine stopped early.
    error: Option<(u64, String)>,
    truncated: bool,

    /// The instructions, or why the listing could not be read.
    decoded: std::result::Result<Vec<(Instruction, flow::Flow)>, String>,

    /// When lifting past undecodable units: what the engine lifted after the first unit
    /// that did not lift, and the units that did not lift. `decoded` ends where a plain
    /// run would have stopped.
    beyond: Vec<pcode::Instruction>,
    skipped: BTreeSet<u64>,
}

impl Window {
    /// Returns the listing that a plain linear run over `range` would print, if the engine
    /// output of this window holds it.
    ///
    /// The listing holds the instructions from `range.start`, one after another, up to the
    /// first of these:
    ///
    /// - A unit that does not lift.
    /// - An instruction that would cross `range.end`.
    /// - `range.end`.
    ///
    /// A run from elsewhere lifts each instruction exactly as one starting there. Flow that
    /// resumes past the point where the decode of the window stopped, such as MSVC jump
    /// tables in `.text` or a marker word, therefore needs no engine run of its own.
    ///
    /// Returns `None` if `range.start` is not where an instruction or skipped unit begins,
    /// or if the listing ends before the range does.
    pub(super) fn serve(&self, range: &Range<u64>) -> Option<Vec<pcode::Instruction>> {
        if self.skipped.contains(&range.start) {
            return Some(Vec::new());
        }
        let first = self.beyond.partition_point(|i| i.address < range.start);
        if self.beyond.get(first)?.address != range.start {
            return None;
        }
        let mut cursor = range.start;
        let mut listing = Vec::new();

        for instruction in &self.beyond[first..] {
            if instruction.address != cursor {
                break;
            }
            let end = cursor.checked_add(instruction.size)?;
            if end > range.end {
                return Some(listing);
            }
            listing.push(instruction.clone());
            cursor = end;

            if cursor == range.end {
                return Some(listing);
            }
        }

        self.skipped.contains(&cursor).then_some(listing)
    }
}

/// Time limit for the first attempt at a background decoding window.
///
/// It keeps a stuck window from holding a job.
const BACKGROUND_TIME: Duration = Duration::from_secs(2);

/// Time limit for a decoding window lifted in the foreground.
const FOREGROUND_TIME: Duration = Duration::from_secs(120);

/// Lifts `range` linearly on the decode server for `decoder`.
///
/// If `past` is true, the engine notes and skips each unit that does not lift and goes on
/// to the end of the range. If `background` is true, the lift waits for a background engine
/// slot.
///
/// # Errors
///
/// Returns the engine failure, such as a range that does not start in mapped memory.
pub(crate) fn lift(
    decoder: &server::Key,
    range: Range<u64>,
    past: bool,
    cancel: &Cancellation,
    background: bool,
) -> Result<Listing> {
    let length = range.end - range.start;
    let request = Request::Lift(Lift {
        window: kirin_engine_protocol::Window {
            start: range.start,
            count: Some(u32::try_from(length).unwrap_or(u32::MAX)),
            bytes: Some(length),
        },
        past_undecodable: past,
    });
    let ask = |timeout| server::ask(decoder, request.clone(), cancel, timeout, background);
    let answer = match ask(if background {
        BACKGROUND_TIME
    } else {
        FOREGROUND_TIME
    }) {
        // A background engine runs niced beside others and the user's decompiles, so a
        // window that takes half a second alone can pass its limit on a busy machine.
        // Running out of time says nothing about the bytes: the window runs again with the
        // foreground limit, so what decodes never depends on timing.
        Err(Error::Engine(message)) if background && message == process::TIMED_OUT => {
            ask(FOREGROUND_TIME)
        }
        answer => answer,
    }?;
    let (Answer::Lifted(lifted), _) = answer else {
        return Err(crate::engine::unexpected());
    };
    Listing::of(lifted)
}

// Converts one linear decode from `requested.start` into instructions and flow, as far
// as the engine went.
fn convert_window(mut listing: Listing, program: &Program, requested: Range<u64>) -> Window {
    // A run past undecodable units reads as the plain run up to the first
    // of them (stopped there, truncated), plus what lies beyond it.
    let beyond = match listing.skipped.first() {
        Some(first) => {
            let at = listing
                .instructions
                .partition_point(|i| i.address < first.0);
            listing.error = Some(first.clone());
            listing.truncated = true;
            listing.instructions.split_off(at)
        }
        None => Vec::new(),
    };
    let mut window = Window {
        notes: listing.notes,
        error: listing.error,
        truncated: listing.truncated,
        decoded: Ok(Vec::new()),
        beyond,
        skipped: listing
            .skipped
            .into_iter()
            .map(|(address, _)| address)
            .collect(),
    };
    window.decoded = convert_instructions(listing.instructions, program, requested).map_err(
        |error| match error {
            Error::Protocol(message) => message,
            other => other.to_string(),
        },
    );

    window
}
