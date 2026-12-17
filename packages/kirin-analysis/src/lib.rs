//! Turning a file into a `Program` with `kirin-engine`.
//!
//! `kirin-engine` is Kirin's analysis engine, built on Kuna.
//!
//! It loads containers, analyzes flow and data, reads debug info, and decompiles functions. The
//! engine runs as a separate process, so a crash or a cancellation in the engine does not take the
//! application down. The separate process isolates the engine, but it does not sandbox it. The
//! engine messages are defined in `kirin-engine-protocol`, and this crate re-exports only its
//! `ENGINE` constant.
//!
//! The [`extension`] module starts the extension host process in the same way, with the process
//! limits of the engine.

pub mod data;
pub mod debug_info;
pub mod extension;
pub mod identifier;
pub mod noreturn;
pub mod paths;
pub mod raw_guess;
pub mod references;
pub mod signatures;
pub mod source;

mod analyze;
mod decode;
mod decompile;
mod engine;
mod load;
mod peripherals;

pub use analyze::Analysis;
pub use decode::{DecodeSession, Decoded, free_seeds, isa, pcode};
pub use engine::{
    Engine,
    gate::{EngineCount, background_parallelism, engine_ceiling, set_engine_count},
    memory::{MINIMUM_LIMIT, Memory, MemoryPolicy, automatic_limit, memory_now, set_memory_policy},
    process::{Cancellation, yield_thread_to_foreground},
    server, set_engine_path,
};
pub use load::archive;

use std::fmt;

use kirin_core::note::{Failure, Refusal, Unsupported};

pub use kirin_engine_protocol::ENGINE;

/// Error returned by engine runs, loaders and decoders in this crate.
///
/// `kirin-app` turns an error into text for the user. `Display` writes English for logs.
#[derive(Debug)]
pub enum Error {
    /// I/O error (e.g. an input file that cannot be read).
    Io(std::io::Error),

    /// Engine output or decoded data was malformed, or a Kirin invariant does not hold.
    Protocol(String),

    /// The engine ran but reported a failure, or its process failed. The text is not translated.
    Engine(String),

    /// The input or the engine build is not supported.
    Unsupported(Unsupported),

    /// The request cannot be carried out until the user changes something.
    Refused(Refusal),

    /// The engine did not answer within its time limit.
    TimedOut,

    /// The engine wrote more output than a request allows.
    OutputLimit,

    /// The engine ran out of memory.
    Memory {
        /// Memory cap in bytes. It is `None` if the engine ran without a cap.
        limit: Option<u64>,
    },
    /// The run was cancelled through a `Cancellation`.
    Cancelled,
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Io(error) => write!(f, "{error}"),
            Self::Protocol(error) | Self::Engine(error) => f.write_str(error),
            Self::Unsupported(unsupported) => write!(f, "Unsupported: {unsupported:?}"),
            Self::Refused(refusal) => write!(f, "Refused: {refusal:?}"),
            Self::TimedOut => f.write_str("Engine query timed out"),
            Self::OutputLimit => f.write_str("Engine output exceeded the query limit"),
            Self::Memory { limit: Some(limit) } => {
                write!(
                    f,
                    "Engine stopped at its memory limit of {} MiB",
                    limit >> 20
                )
            }
            Self::Memory { limit: None } => f.write_str("The engine ran out of memory"),
            Self::Cancelled => f.write_str("Analysis cancelled"),
        }
    }
}

impl From<&Error> for Failure {
    fn from(error: &Error) -> Self {
        match error {
            Error::Io(error) => Self::Io(error.to_string()),
            Error::Protocol(text) => Self::Protocol(text.clone()),
            Error::Engine(text) => Self::Engine(text.clone()),
            Error::Unsupported(unsupported) => Self::Unsupported(unsupported.clone()),
            Error::Refused(refusal) => Self::Refused(refusal.clone()),
            Error::TimedOut => Self::TimedOut,
            Error::OutputLimit => Self::OutputLimit,
            Error::Memory { limit } => Self::Memory { limit: *limit },
            Error::Cancelled => Self::Cancelled,
        }
    }
}

impl std::error::Error for Error {}
impl From<std::io::Error> for Error {
    fn from(error: std::io::Error) -> Self {
        Self::Io(error)
    }
}

impl From<serde_json::Error> for Error {
    fn from(error: serde_json::Error) -> Self {
        Self::Protocol(format!("Invalid Kuna response: {error}"))
    }
}

/// Result type used throughout this crate.
pub type Result<T> = std::result::Result<T, Error>;
