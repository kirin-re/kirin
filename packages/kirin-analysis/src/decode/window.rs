//! Decoding on a decode server, one window at a time.
//!
//! The listings of the windows are converted into instructions.

use super::{Linear, convert::convert_instructions, pcode::Listing};
use crate::{
    Cancellation, Engine, Error, Result,
    engine::{process, server},
};
use kirin_core::program::Program;
use kirin_engine_protocol::{Answer, Input, Purpose, Request};
use std::{ops::Range, time::Duration};

impl Engine {
    /// Returns the decode server that reads the code of `program` through `input`.
    ///
    /// The server runs in the ISA mode `isa` if one is given.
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

    /// Decodes each of `ranges` linearly on `decoder` in a single engine request.
    ///
    /// Returns the instructions and notes of each range in order.
    ///
    /// The notes include the address where decoding stopped early, if it did.
    pub(super) fn linear(
        &self,
        decoder: &server::Key,
        program: &Program,
        ranges: &[Range<u64>],
        cancel: &Cancellation,
        verified: bool,
    ) -> Result<Vec<(Linear, Vec<String>)>> {
        let mut decoded = Vec::with_capacity(ranges.len());
        for (listing, range) in lift(decoder, ranges, cancel, verified)?
            .into_iter()
            .zip(ranges)
        {
            let shown = format!("0x{:x}-0x{:x}", range.start, range.end);
            let mut notes = listing.notes;
            if let Some((address, message)) = &listing.error {
                notes.push(format!(
                    "Decoding {shown} stopped at 0x{address:x}: {message}"
                ));
            }
            if listing.truncated {
                notes.push(format!("Decoding {shown} is incomplete"));
            }
            let instructions = convert_instructions(listing.instructions, program, range.clone())?;
            decoded.push((
                self.unbundle(decoder, program, instructions, cancel)?,
                notes,
            ));
        }
        Ok(decoded)
    }

    /// Lifts each of `windows` on `decoder` in a single engine request and returns their
    /// instructions in order.
    ///
    /// Each window ends at the first code unit that does not decode. Walked decoding reads
    /// gaps that may contain data, so the engine does not report such a stop as a note.
    pub(super) fn windows(
        &self,
        decoder: &server::Key,
        program: &Program,
        windows: &[Range<u64>],
        cancel: &Cancellation,
        verified: bool,
        notes: &mut Vec<String>,
    ) -> Result<Linear> {
        let mut decoded = Vec::new();
        for (listing, range) in lift(decoder, windows, cancel, verified)?
            .into_iter()
            .zip(windows)
        {
            notes.extend(listing.notes);
            let window = convert_instructions(listing.instructions, program, range.clone())?;
            decoded.extend(self.unbundle(decoder, program, window, cancel)?);
        }
        Ok(decoded)
    }
}

/// Time limit for the first attempt at a background decoding window.
///
/// A window that exceeds it is lifted again with [`FOREGROUND_TIME`].
const BACKGROUND_TIME: Duration = Duration::from_secs(2);

/// Time limit for a decoding window lifted in the foreground, and for the retry of a
/// background window.
const FOREGROUND_TIME: Duration = Duration::from_secs(120);

/// Lifts each of `windows` linearly on the decode server for `decoder`.
///
/// If `background` is true, the lift waits for a background engine slot.
///
/// # Errors
///
/// - Returns the engine's error if the engine fails. A window that does not start in mapped memory
///   is one cause.
/// - Returns `Error::Protocol` if the engine lifts another number of windows than requested.
pub(crate) fn lift(
    decoder: &server::Key,
    windows: &[Range<u64>],
    cancel: &Cancellation,
    background: bool,
) -> Result<Vec<Listing>> {
    let request = Request::Lift(
        windows
            .iter()
            .map(|range| {
                let length = range.end - range.start;
                kirin_engine_protocol::Window {
                    start: range.start,
                    count: Some(u32::try_from(length).unwrap_or(u32::MAX)),
                    bytes: Some(length),
                }
            })
            .collect(),
    );
    let ask = |timeout| server::ask(decoder, request.clone(), cancel, timeout, background);
    let answer = match ask(if background {
        BACKGROUND_TIME
    } else {
        FOREGROUND_TIME
    }) {
        // A background engine runs niced beside other engines and the user's decompiles, so a
        // window can exceed its time limit on a busy machine. A timeout is not a fault in the
        // bytes. The window therefore runs again with the foreground limit so that the
        // result never depends on timing.
        Err(Error::Engine(message)) if background && message == process::TIMED_OUT => {
            ask(FOREGROUND_TIME)
        }
        answer => answer,
    }?;
    let (Answer::Lifted(lifted), _) = answer else {
        return Err(crate::engine::unexpected());
    };
    if lifted.len() != windows.len() {
        return Err(Error::Protocol(
            "The engine lifted another number of windows than requested".into(),
        ));
    }
    lifted.into_iter().map(Listing::of).collect()
}
