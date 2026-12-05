//! Turns a file into a `Program`: container loading, flow analysis and
//! decompilation, through Kuna, Kirin's headless analysis engine.
//!
//! Kuna runs out-of-process for cancellation and crash isolation (not sandboxing);
//! its CLI and server wire protocols are private to this crate.
mod analyze;
mod decode;
mod decompile;
mod engine;
pub mod identifier;
mod load;
pub mod paths;
pub mod signatures;
pub mod source;
pub use analyze::Analysis;
pub use decode::{DecodeSession, free_seeds, isa};
pub use engine::{
    Kuna,
    gate::{EngineCount, background_parallelism, engine_ceiling, set_engine_count},
    memory::{MINIMUM_LIMIT, Memory, MemoryPolicy, automatic_limit, memory_now, set_memory_policy},
    process::Cancellation,
    server,
};
pub use load::archive;
use std::fmt;

pub const TESTED_VERSION: &str = "1.1011-kirin.15";
#[derive(Debug)]
pub enum Error {
    Io(std::io::Error),
    Protocol(String),
    Engine(String),
    Unsupported(String),
    /// The engine reached its memory cap; `limit` is in bytes.
    Memory {
        limit: u64,
    },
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
pub type Result<T> = std::result::Result<T, Error>;
