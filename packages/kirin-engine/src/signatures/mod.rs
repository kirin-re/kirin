//! Signatures: library names for known functions (FLIRT and function-ID databases), and
//! fingerprints of named functions written as signature files.

mod code;
mod export;
mod identify;

use crate::decompile::Session;
use kirin_engine_protocol::{
    Identified, Identify, SignatureRecord, SignatureRecords, SignaturesWritten, WriteSignatures,
};

/// Names library functions at the request's function starts.
///
/// # Errors
///
/// Returns an error if the program's code cannot be read again.
pub fn identify(session: &Session, request: &Identify) -> Result<Identified, String> {
    code::read(session, |code| {
        identify::identify(session.program(), code, request)
    })
}

/// Fingerprints the request's named functions.
///
/// # Errors
///
/// Returns an error if the program's code cannot be read again, or its decoder is not SLEIGH.
pub fn records(
    session: &Session,
    request: &SignatureRecords,
) -> Result<Vec<SignatureRecord>, String> {
    code::read(session, |code| {
        export::records(session.program(), code, request)
    })?
}

/// Writes the request's records as signature files.
///
/// # Errors
///
/// Returns an error if a file cannot be written or a record pattern is malformed.
pub fn write(session: &Session, request: &WriteSignatures) -> Result<SignaturesWritten, String> {
    code::read(session, |code| {
        export::write(session.program(), code, request)
    })?
}

// Sets the number of decode lanes that the listing walk reads from the environment.
fn set_lanes(lanes: usize) {
    // SAFETY: every request runs in its own forked, single-threaded process, so no other
    // thread reads the environment.
    unsafe {
        std::env::set_var(
            kuna_analysis::listing::kuna_pdecode::DECODE_JOBS_ENV,
            lanes.to_string(),
        )
    };
}
