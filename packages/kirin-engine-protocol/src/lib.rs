//! Messages between Kirin and its engine process, `kirin-engine`, and their framing.
//!
//! Every message is a postcard-encoded frame (`frame`). The engine writes [`Hello`]
//! first on every transport, so Kirin can refuse an engine built from other message
//! definitions. Then:
//!
//! - **One-off runs** read one [`Query`] from stdin and write one [`Reply`] or
//!   [`Failure`] to stdout.
//! - **Servers** (`kirin-engine serve`) read an [`Open`] that loads a program, then any
//!   number of [`Envelope`]s holding a [`Request`], and answer each with an
//!   [`Envelope`] holding an [`Answer`] for the same id.

pub mod frame;
mod input;
mod messages;
mod pcode;
mod types;

pub use input::{Backing, Input, MemoryMap, Region};
pub use messages::*;
pub use pcode::{Op, Opcode, Varnode};
pub use types::{EngineBits, EngineField, EngineRecord, EngineTypes};

/// Version of the message definitions.
///
/// Postcard is not self-describing, so Kirin and the engine must agree on every message.
/// Raise this version whenever the encoded form of a message changes, including a change to a
/// `kirin-core` type that a message carries. Comments and code that does not change a type do
/// not count.
pub const PROTOCOL: u32 = 1;

/// Kuna build of the engine, the tag of the Kuna fork it pins, such as `kirin-v1.1016.1`.
///
/// Engine output can change with each build, so results kept across sessions record it.
pub const ENGINE: &str = include_str!(concat!(env!("OUT_DIR"), "/engine"));

/// First frame the engine writes on every transport.
///
/// Its form never changes, so that Kirin can read the hello of an engine of any version.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct Hello {
    /// The [`PROTOCOL`] the engine was built with.
    pub protocol: u32,

    /// The [`ENGINE`] the engine was built with.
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

/// Wraps a server request or answer with the id that pairs them.
#[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
pub struct Envelope<T> {
    pub id: u64,
    pub body: T,

    /// If true, the request runs at [`BACKGROUND_NICENESS`] where the server forks for it.
    ///
    /// Background work then leaves its cores to the interface and to the reference walk,
    /// which every background decode waits on. Answers leave it false.
    pub background: bool,
}

/// Unix niceness of background engine work.
pub const BACKGROUND_NICENESS: i32 = 10;
