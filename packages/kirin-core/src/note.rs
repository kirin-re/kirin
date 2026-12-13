//! Notes and failures that analysis reports to the user.
//!
//! Each [`Note`] describes a part of the analysis that was limited or unavailable. The
//! loader, the engine, and Kirin's own passes add notes while the program opens and while it is
//! decoded in the background. The analysis cache stores them with the program.
//!
//! A [`Failure`] is a failed operation in a form that a note can contain. [`Unsupported`] and
//! [`Refusal`] list the conditions that the user can understand and act on. `kirin-app` turns all
//! of these into text.
//!
//! Some variants contain text that is not translated. That text comes from the engine, from the
//! operating system, or from a file-format parser. It describes details that only make sense
//! in the words of the tool that produced them.

use crate::raw_image::RawImageProblem;
use serde::{Deserialize, Serialize};
use std::{ops::Range, path::PathBuf};

/// Message for the user about a part of the analysis that was limited or unavailable.
#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum Note {
    /// Note that the engine reported while it lifted code. The text is Kuna's.
    Engine(String),

    /// The loader could not read the imports of the image. `reason` is the parser's text.
    ImportsUnreadable { reason: String },

    /// The loader could not read the exports of the image. `reason` is the parser's text.
    ExportsUnreadable { reason: String },

    /// The engine could not demangle the names of the image.
    NamesNotDemangled { failure: Failure },

    /// The image has alternative mappings of its ELF segments. Analysis uses only the primary one.
    Overlays { count: usize },

    /// Some load-time fixups could not be read, so those slots show the raw file bytes.
    ///
    /// `reason` is the engine's text.
    FixupsIncomplete { reason: String },

    /// Not all stored pointers can be typed automatically. `reason` is the engine's text.
    PointersIncomplete { reason: String },

    /// Function discovery failed for a raw image. `reason` is the engine's text.
    DiscoveryUnavailable { reason: String },

    /// Decoding from the labels of a program without discovered functions failed.
    LabelDecodingFailed { failure: Failure },

    /// Decoding of `range` stopped at `address`, before the end of the range.
    ///
    /// `reason` is the engine's text.
    DecodingStopped {
        range: Range<u64>,
        address: u64,
        reason: String,
    },

    /// The engine decoded only a part of `range`.
    DecodingIncomplete { range: Range<u64> },

    /// `count` instructions that the reference walk decoded in `range` decoded differently in the
    /// listing.
    WalkMismatch { count: usize, range: Range<u64> },

    /// Automatic decoding of the function at `address` failed.
    AutomaticDecodingFailed { address: u64, failure: Failure },

    /// Function discovery from code pointers in data failed.
    PointerDiscoveryFailed { failure: Failure },

    /// The engine could not find the strings of the program.
    StringsUnavailable { failure: Failure },

    /// The reference walk failed.
    ReferencesUnavailable { failure: Failure },

    /// A signature file from the analysis options does not exist.
    SignatureFileMissing { path: PathBuf },

    /// The engine did not use a signature file. `reason` is the engine's text.
    SignatureFileUnused { path: PathBuf, reason: String },

    /// Matching the signature files failed.
    SignatureMatchingFailed { failure: Failure },

    /// The debug info of the program could not be read.
    ///
    /// `reason` is text for the user, in the language of the interface.
    DebugInfoUnavailable { reason: String },

    /// Automatic analysis paused because Kirin uses more memory than the allowance permits.
    ///
    /// Both sizes are in bytes. Either is `None` if the system did not report it.
    AnalysisPaused {
        resident: Option<u64>,
        available: Option<u64>,
    },

    /// Saved code at `address` is not decoded, because the memory layout override removes it.
    SavedCodeSuspended { address: u64 },

    /// Saved data at `address` is not defined, because its bytes are not mapped.
    SavedDataUnmapped { address: u64 },

    /// Background analysis stopped.
    ///
    /// `reason` is text for the user, in the language of the interface.
    AnalysisStopped { reason: String },

    /// The analysis could not be rebuilt.
    ///
    /// `reason` is text for the user, in the language of the interface.
    RebuildFailed { reason: String },

    /// The analysis could not be saved to the analysis cache.
    ///
    /// `reason` is text for the user, in the language of the interface.
    CacheNotSaved { reason: String },

    /// New analysis options were not applied.
    ///
    /// `reason` is text for the user, in the language of the interface.
    OptionsNotApplied { reason: String },

    /// The saved classifications could not be applied over the analysis.
    ///
    /// `reason` is text for the user, in the language of the interface.
    ClassificationFailed { reason: String },
}

/// Failed analysis operation in a form that can be stored and compared.
///
/// `kirin_analysis::Error` converts into it. The texts of `Io`, `Protocol`, and `Engine` are not
/// translated.
#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum Failure {
    /// I/O error, as the operating system describes it.
    Io(String),

    /// Diagnostic for malformed engine output or a broken invariant.
    Protocol(String),

    /// Failure that the engine reported, or that stopped the engine process.
    Engine(String),

    /// The input or the engine build is not supported.
    Unsupported(Unsupported),

    /// The request cannot be carried out until the user changes something.
    Refused(Refusal),

    /// The engine did not respond within its time limit.
    TimedOut,

    /// The engine wrote more output than a request allows.
    OutputLimit,

    /// The engine ran out of memory.
    ///
    /// `limit` is the memory cap in bytes. It is `None` if the engine had no cap.
    Memory { limit: Option<u64> },

    /// The operation was cancelled.
    Cancelled,
}

/// Input or engine build that Kirin cannot work with.
#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum Unsupported {
    /// The file is a static library, whose members are imported one at a time.
    StaticLibrary,

    /// The file is not a container format that the loader reads. `detail` is the parser's text.
    UnknownContainer { detail: String },

    /// The container is malformed. `detail` is the loader's text.
    Malformed { detail: String },

    /// The container has no segments that Kirin can map.
    NoMappedSegments,

    /// The image has compressed sections that are loaded into memory.
    CompressedSections,

    /// The file is a relocatable object in a format other than ELF and COFF.
    ObjectFormat { format: String },

    /// The relocatable object has no sections that are loaded into memory.
    NoAllocatedSections,

    /// The file is a thin archive that points to external member files instead of embedding them.
    ThinArchive,

    /// A thin archive's member file does not exist.
    ThinMemberMissing { path: PathBuf },

    /// The archive has no member that matches `selector`.
    NoMember { selector: String },

    /// The raw image settings do not fit the file.
    RawImage(RawImageProblem),

    /// The engine uses protocol `found`, but this build of Kirin uses `expected`.
    EngineProtocol { found: u32, expected: u32 },

    /// The engine is built on Kuna tag `found`, but this build of Kirin expects `expected`.
    EngineBuild { found: String, expected: String },
}

/// Request that Kirin refuses until the user changes something.
#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum Refusal {
    /// The file changed since it was imported.
    InputChanged,

    /// The file changed while Kirin read it.
    InputChangedWhileRead,

    /// No file with the content hash `identity` is registered.
    FileUnavailable { identity: String },

    /// A region of a raw image reads a file that is not available.
    RegionFileUnavailable,

    /// The configured SVD file changed or is unavailable.
    SvdUnavailable,

    /// The range to disassemble overlaps memory whose mapping the user changed.
    DisassemblyInChangedMapping,

    /// The program to decompile has memory whose mapping the user changed.
    DecompileWithChangedMapping,

    /// The address to decompile is not the start of a known function.
    NotAFunction,

    /// No instruction decodes at `address`.
    NoInstructionAt { address: u64 },

    /// No instruction decodes in `range`.
    NoInstructionsIn { range: Range<u64> },

    /// `address` is not in mapped memory.
    Unmapped { address: u64 },

    /// The range to disassemble is empty or is not inside contiguous mapped memory.
    RangeUnmapped { range: Range<u64> },

    /// The range to disassemble overlaps defined data.
    OverlapsData,

    /// The range to disassemble starts or ends inside an existing instruction.
    SplitsInstruction,

    /// The decoded code would end inside an existing instruction.
    DecodingSplitsInstruction,

    /// The function is larger than automatic decoding handles. `limit` is in bytes.
    FunctionTooLarge { limit: u64 },

    /// The name or selector of a local variable is not a valid identifier.
    InvalidLocalName,

    /// The comment is empty, too long, or contains a null character.
    InvalidComment,

    /// The type declaration is empty, too long, or contains control characters.
    InvalidDeclaration,

    /// The decompiler did not apply an annotation. `reason` is the engine's text.
    AnnotationRejected { reason: String },

    /// The program has no named functions to export as signatures.
    NoNamedFunctions,

    /// None of the named functions is long enough to fingerprint.
    NothingToFingerprint,
}
