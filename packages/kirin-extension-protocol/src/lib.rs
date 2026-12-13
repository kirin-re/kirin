//! Messages that Kirin exchanges with its extension host process, `kirin-extension-host`.
//!
//! The host runs one [`Request`] per process. Kirin writes the request to the host's standard
//! input, and the host answers on its standard output:
//!
//! 1. The host writes a [`Hello`], so Kirin can reject a host built from other message
//!    definitions.
//! 2. While the extension runs, the host writes [`Message`]s. For each [`Message::Call`], Kirin
//!    writes one [`Return`] to the host's standard input before the host continues.
//! 3. The host writes [`Message::Done`] and exits.
//!
//! The messages use the frames of `kirin_engine_protocol::frame`.
//!
//! These types are the newest version of the extension API in Rust form. The host converts the
//! calls of extensions built against older API versions into them, so Kirin handles only one
//! version.

use kirin_core::program::ReferenceKind;
use serde::{Deserialize, Serialize};
use std::{ops::Range, path::PathBuf};

/// Version of the message definitions in this crate.
///
/// Postcard is not self-describing, so Kirin and the host must be built from the same message
/// definitions. Raise this version whenever the encoded form of a message changes, including a
/// change to a `kirin-core` type that a message carries.
pub const PROTOCOL: u32 = 1;

/// First frame the host writes. Its encoding does not change across protocol versions.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Hello {
    /// [`PROTOCOL`] version that the host was built with.
    pub protocol: u32,
}

impl Hello {
    /// Returns the hello of this build.
    pub fn current() -> Self {
        Self { protocol: PROTOCOL }
    }
}

//
// MARK: Requests
//

/// Work that one host process does.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub enum Request {
    /// Loads the component and returns its manifest as [`Outcome::Described`].
    Describe(Load),
    /// Loads the component and runs one of its commands.
    ///
    /// The outcome is [`Outcome::Ran`] with the message for the user, if the command returned
    /// one.
    Run {
        load: Load,
        /// ID of the command within the extension.
        command: String,
        invocation: Invocation,
    },
}

/// Component that a request loads.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Load {
    /// Path of the `.wasm` component.
    pub component: PathBuf,

    /// Folder in which the host keeps compiled components between runs. Only Kirin writes to
    /// it.
    pub cache: PathBuf,

    /// Most bytes of linear memory the extension may grow to.
    pub memory: u64,
}

/// Place in the program where the user ran a command.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Invocation {
    /// Address of the cursor.
    pub address: u64,
    /// Selected ranges in order of address. It is empty when the user selected no range.
    pub selection: Vec<Range<u64>>,
}

//
// MARK: Manifests
//

/// Description of an extension that it returns from `describe`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Manifest {
    /// Version of the extension API that the component was built against, such as `0.1.0`.
    pub api: String,
    /// Stable identifier of the extension, such as `example.callers`.
    pub id: String,
    pub name: String,
    /// Version of the extension itself.
    pub version: String,
    pub description: String,
    /// Permissions the extension may ask for.
    pub permissions: Vec<Permission>,
    pub commands: Vec<Command>,
}

/// Capability that an extension declares in its manifest and the user grants.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Permission {
    /// Changing names, comments, and other knowledge of the project.
    EditProject,
}

/// Action that an extension offers to the user.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Command {
    /// Identifier that is unique within the extension.
    pub id: String,
    /// Text of the menu item.
    pub label: String,
    /// One-line summary that the command palette shows.
    pub description: String,
}

//
// MARK: Messages
//

/// Frame that the host writes while it works on a request.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub enum Message {
    /// Call that Kirin answers with one [`Return`].
    Call(Call),
    /// Line for Kirin's log.
    Log { level: Level, text: String },
    /// Progress of the run. `total` is zero when the amount of work is not known.
    Progress {
        done: u64,
        total: u64,
        message: String,
    },
    /// Result of the request. It is the last frame the host writes.
    Done(Result<Outcome, Failure>),
}

/// Importance of a log line.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Level {
    Debug,
    Info,
    Warning,
    Error,
}

/// Successful result of a [`Request`].
#[derive(Clone, Debug, Serialize, Deserialize)]
pub enum Outcome {
    Described(Manifest),
    /// The command finished, with the message it returned for the user.
    Ran(Option<String>),
}

/// Reason a request failed.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Failure {
    /// The component is not an extension of an API version that this host runs. The string is
    /// the reason, such as the versions it found.
    Unsupported(String),
    /// The component could not be read, compiled, or instantiated.
    Load(String),
    /// The extension trapped, such as on a panic or by passing its memory limit.
    Trap(String),
    /// The extension's manifest is malformed. The string says which field.
    Manifest(String),
    /// The command returned an error. The string is its message for the user.
    Command(String),
}

//
// MARK: Calls
//

/// Call from the extension to Kirin. Each variant is one function of the WIT `program` or
/// `project` interfaces.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Call {
    Info,
    Regions,
    Functions {
        start: u64,
        limit: u32,
    },
    FunctionAt(u64),
    Instructions {
        start: u64,
        limit: u32,
    },
    ReadBytes(Range<u64>),
    Name(u64),
    Annotation(u64, AnnotationKind),
    ReferencesTo {
        target: u64,
        limit: u32,
    },
    ReferencesFrom(u64),
    SetAnnotation {
        address: u64,
        kind: AnnotationKind,
        value: String,
    },
}

/// Answer to a [`Call`]. Each call has one variant of answer.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Return {
    Info(ProgramInfo),
    Regions(Vec<Region>),
    Functions(Vec<Function>),
    Function(Option<Function>),
    Instructions(Vec<Instruction>),
    Bytes(Result<Vec<u8>, CallError>),
    Text(Option<String>),
    References(Vec<Reference>),
    Edited(Result<(), CallError>),
}

/// Reason a host call failed.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum CallError {
    /// The call needs a permission that the user has not granted.
    Denied(Permission),
    /// An argument is out of range or malformed. The text explains which.
    Invalid(String),
}

/// Kind of free-text annotation at an address.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum AnnotationKind {
    Name,
    Comment,
    FunctionComment,
}

/// Facts about the loaded program.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProgramInfo {
    pub name: String,
    pub architecture: String,
    pub language: Option<String>,
    pub pointer_size: u8,
    pub big_endian: bool,
    pub entry: u64,
}

/// Mapped region of memory.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Region {
    pub name: String,
    pub range: Range<u64>,
    pub readable: bool,
    pub writable: bool,
    pub executable: bool,
}

/// Function as extensions see it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Function {
    pub entry: u64,
    /// Name shown in the listing, including the user's rename.
    pub name: String,
    pub extent: Range<u64>,
    pub noreturn: bool,
}

/// Decoded machine instruction.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Instruction {
    pub address: u64,
    pub bytes: Vec<u8>,
    pub mnemonic: String,
    pub operands: String,
}

/// Reference from an instruction or data item to an address.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Reference {
    pub source: u64,
    pub target: u64,
    pub kind: ReferenceKind,
}
