//! Decoding windows: linear lifts of ranges on a decode server, converted to instructions.

use super::{Linear, convert::convert_instructions, pcode::Listing};
use crate::{
    Cancellation, Engine, Error, Result,
    engine::{process, server},
};
use kirin_core::program::Program;
use kirin_engine_protocol::{Answer, Input, Purpose, Request};
use std::{ops::Range, time::Duration};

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
        let listing = lift(decoder, std::slice::from_ref(&range), cancel, verified)?
            .pop()
            .expect("a lift answers each window it was asked for");
        let shown = format!("0x{:x}-0x{:x}", range.start, range.end);
        notes.extend(listing.notes.iter().cloned());
        if let Some((address, message)) = &listing.error {
            notes.push(format!(
                "Decoding {shown} stopped at 0x{address:x}: {message}"
            ));
        }
        if listing.truncated {
            notes.push(format!("Decoding {shown} is incomplete"));
        }
        let decoded = convert_instructions(listing.instructions, program, range)?;
        self.unbundle(decoder, program, decoded, cancel)
    }

    /// Lifts each of `windows` on `decoder` in a single engine request and returns their
    /// instructions in order.
    ///
    /// Each window ends at the first code unit that does not decode. Walked decoding reads
    /// gaps that may hold data this way, so a stop is not noted.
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
/// It keeps a stuck window from holding a job.
const BACKGROUND_TIME: Duration = Duration::from_secs(2);

/// Time limit for a decoding window lifted in the foreground.
const FOREGROUND_TIME: Duration = Duration::from_secs(120);

/// Lifts each of `windows` linearly on the decode server for `decoder`.
///
/// If `background` is true, the lift waits for a background engine slot.
///
/// # Errors
///
/// Returns the engine failure, such as a window that does not start in mapped memory.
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
    if lifted.len() != windows.len() {
        return Err(Error::Protocol(
            "The engine lifted another number of windows than requested".into(),
        ));
    }
    lifted.into_iter().map(Listing::of).collect()
}
