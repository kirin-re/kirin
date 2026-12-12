//! Program analysis with `kirin-engine`.
//!
//! This crate turns a file into a `Program` with `kirin-engine`, Kirin's analysis engine built on
//! Kuna.
//!
//! It loads containers, analyzes flow and data, reads debug info, and decompiles functions. The
//! engine runs as a separate process, so a crash or a cancellation in the engine does not take the
//! application down. The separate process isolates the engine, but it does not sandbox it. The
//! engine messages are defined in `kirin-engine-protocol`, and this crate re-exports only its
//! `ENGINE` constant.

pub mod data;
pub mod debug_info;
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
pub use decode::{DecodeSession, Decoded, free_seeds, isa};
pub use engine::{
    Engine,
    gate::{EngineCount, background_parallelism, engine_ceiling, set_engine_count},
    memory::{MINIMUM_LIMIT, Memory, MemoryPolicy, automatic_limit, memory_now, set_memory_policy},
    process::{Cancellation, yield_thread_to_foreground},
    server, set_engine_path,
};
pub use load::archive;

use std::fmt;

pub use kirin_engine_protocol::ENGINE;

/// Error returned by engine runs, loaders and decoders in this crate.
#[derive(Debug)]
pub enum Error {
    /// I/O error (e.g. an input file that cannot be read).
    Io(std::io::Error),

    /// Engine output or decoded data was malformed.
    Protocol(String),

    /// The engine ran but reported a failure.
    Engine(String),

    /// The input, the request, or the engine build is not supported.
    Unsupported(String),

    /// The engine reached its memory cap.
    Memory {
        /// Memory cap in bytes.
        limit: u64,
    },
    /// The run was cancelled through a `Cancellation`.
    Cancelled,
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Io(error) => write!(f, "{error}"),
            Self::Protocol(error) | Self::Engine(error) | Self::Unsupported(error) => {
                f.write_str(error)
            }
            Self::Cancelled => f.write_str("Analysis cancelled"),
            Self::Memory { limit } => write!(
                f,
                "Analysis needs more than the {:.1} GiB of memory available to it. \
                 Close other applications and try again.",
                *limit as f64 / (1u64 << 30) as f64
            ),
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
