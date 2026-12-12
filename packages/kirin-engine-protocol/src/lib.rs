//! Messages that Kirin exchanges with its engine process, `kirin-engine`.
//!
//! Each message is sent as one postcard-encoded frame (see [`frame`]). On every transport,
//! the engine writes a [`Hello`] first, so Kirin can reject an engine built from other
//! message definitions. After that, the engine works in one of two modes:
//!
//! - **One-off runs** read one [`Query`] from stdin and write one [`Reply`] or
//!   [`Failure`] to stdout.
//! - **Servers** (`kirin-engine serve`) read an [`Open`] that loads a program. They then
//!   read any number of [`Envelope`]s that contain a [`Request`]. For each request, the
//!   server writes an [`Envelope`] with the same id that contains an [`Answer`].

pub mod frame;
mod input;
mod messages;
mod pcode;
mod types;

pub use input::{Backing, Input, MemoryMap, Region};
pub use messages::*;
pub use pcode::{Op, Opcode, Varnode};
pub use types::{EngineBits, EngineField, EngineRecord, EngineTypes};

/// Version of the message definitions in this crate.
///
/// Postcard is not self-describing, so Kirin and the engine must be built from the same
/// message definitions.
///
/// Raise this version whenever the encoded form of a message changes. That includes a change
/// to a `kirin-core` type that a message carries. A change that leaves every encoded form the
/// same does not need a new version.
pub const PROTOCOL: u32 = 1;

/// Tag of the Kuna fork that the engine pins, read from `kirin-engine/Cargo.toml` at build time.
///
/// Engine output can change with each build, so the results that Kirin stores across sessions
/// record this tag.
pub const ENGINE: &str = include_str!(concat!(env!("OUT_DIR"), "/engine"));

/// First frame the engine writes on every transport.
///
/// The encoding of `Hello` does not change across protocol versions. Kirin can therefore read the
/// hello of any engine and reject one whose protocol or engine tag differs from this build.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct Hello {
    /// [`PROTOCOL`] version that the engine was built with.
    pub protocol: u32,

    /// [`ENGINE`] tag that the engine was built with.
    pub engine: String,
}

impl Hello {
    /// Returns the hello of this build.
    pub fn current() -> Self {
        Hello {
            protocol: PROTOCOL,
            engine: ENGINE.to_owned(),
        }
    }
}

/// Server request or answer, tagged with the id that pairs the two.
#[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
pub struct Envelope<T> {
    /// Id shared by a request and its answer. A [`Request::Cancel`] refers to the id of the
    /// request it stops.
    pub id: u64,
    /// Request or answer that the envelope carries.
    pub body: T,

    /// If true, the server runs the request in its forked copy at [`BACKGROUND_NICENESS`].
    ///
    /// Background work runs at a lower priority than the interface and foreground engines, so
    /// they stay responsive while several engines decode at once. Answers set this to false.
    pub background: bool,
}

/// Unix niceness of background engine work.
///
/// A higher value gives the work a lower priority.
pub const BACKGROUND_NICENESS: i32 = 10;
