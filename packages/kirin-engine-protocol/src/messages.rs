//! Requests and answers of one-off runs and servers.

use crate::{Input, Op};
use kirin_core::{
    data::{DataSymbol, Encoding},
    decompiler::{
        CallSite, Constant, Declaration, EngineType, LineMapping, Split, TokenKind, UnionEdge,
        UnionField, Variable,
    },
    program::{InstructionReference, LoadFixup, WalkedInstruction, WalkedTable},
    types::EngineTypes,
};
use serde::{Deserialize, Serialize};
use std::path::PathBuf;

/// Why a request failed.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Failure {
    /// The engine's own message, such as a load error or a panic.
    Engine(String),

    /// The request allocated more than its allowance.
    OutOfMemory,

    /// The request was cancelled.
    Cancelled,
}

//
// MARK: One-off runs
//

/// Request of a one-off run.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub enum Query {
    /// Loads a program and lists its functions.
    Discover {
        input: Input,

        /// Decode lanes for discovery. `None` lets the engine choose.
        lanes: Option<usize>,
    },

    /// Lists the strings in the mapped bytes of a program.
    Strings { input: Input },

    /// Demangles each name, keeping its position.
    Demangle { names: Vec<String> },

    /// Lists the registers of a CMSIS-SVD device description.
    SvdRegisters { path: PathBuf },

    /// Lists the members of an archive.
    ArchiveMembers { path: PathBuf },

    /// Lists the targets a raw image can be imported for.
    Targets,
}

/// Answer of a one-off run, in the variant of its [`Query`].
#[derive(Clone, Debug, Serialize, Deserialize)]
pub enum Reply {
    Discovered(Discovery),
    Strings(Vec<FoundString>),

    /// Each name demangled, or `None` where the name is not mangled.
    Demangled(Vec<Option<String>>),

    /// Registers sorted by address.
    SvdRegisters(Vec<DataSymbol>),
    ArchiveMembers(Vec<ArchiveMember>),

    /// Targets in the order of the language definitions.
    Targets(Vec<kirin_core::raw_image::Target>),
}

/// Functions of a program and the facts its load established.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Discovery {
    /// SLEIGH language the program loaded in.
    pub target: String,

    /// Why discovery found no executable function, if it found none.
    pub error: Option<String>,
    pub functions: Vec<Function>,
    pub load_facts: LoadFacts,
}

/// Function the engine discovered.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Function {
    pub name: String,
    pub address: u64,
    pub size: u64,

    /// For a relocatable object, where the function is in its section.
    pub object_location: Option<ObjectLocation>,
}

/// Place in a section of a relocatable object.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ObjectLocation {
    pub section_index: usize,
    pub offset: u64,
}

/// What the loader did to the file, and facts it read from metadata.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct LoadFacts {
    /// Slots whose loaded bytes differ from the file, sorted by address.
    pub fixups: Vec<LoadFixup>,

    /// Why some fixups could not be read, if any could not.
    pub fixups_incomplete: Option<String>,

    /// Data slots that hold a pointer, sorted by slot.
    pub pointers: Vec<DataPointer>,
    pub pointer_coverage: PointerCoverage,

    /// Starts of the functions that never return, sorted.
    pub noreturn: Vec<u64>,

    /// Extents of single functions, from unwind or debug metadata, sorted.
    pub function_bodies: Vec<(u64, u64)>,
}

/// Data slot holding a pointer.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct DataPointer {
    pub slot: u64,

    /// Width of the slot in bytes.
    pub width: u8,
}

/// How much of the program's data pointers [`LoadFacts::pointers`] lists.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum PointerCoverage {
    /// Every pointer the metadata lists.
    Complete,

    /// The pointers in the part of the metadata that could be read.
    Partial { reason: Option<String> },

    /// The program keeps pointer metadata of a kind the engine does not read.
    Unsupported { reason: Option<String> },

    /// The program keeps no pointer metadata.
    #[default]
    None,
}

/// String found in mapped bytes.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct FoundString {
    pub address: u64,

    /// Length in bytes, including the terminator.
    pub byte_length: u64,

    /// Encoding of the characters: ASCII, UTF-8 with a multi-byte sequence, or
    /// little-endian UTF-16.
    pub encoding: Encoding,
    pub nul_terminated: bool,
    pub text: String,
}

/// Member of an archive.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ArchiveMember {
    /// Selector for the member, `name` or `name#K`.
    pub selector: String,
    pub size: u64,

    /// If true, the engine can load the member as an object file.
    pub object: bool,
}

//
// MARK: Servers
//

/// First message to a server: the program it loads and keeps loaded.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Open {
    pub input: Input,
    pub purpose: Purpose,

    /// Bytes each request may allocate beyond the loaded program, where the platform can
    /// limit it.
    pub memory: Option<u64>,
}

/// What a server's program is loaded for.
#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum Purpose {
    /// Decompiling, identifying and fingerprinting functions.
    Decompile {
        /// Types installed before the load-time passes, so debug info adopts them.
        types: EngineTypes,

        /// Program-scoped directives applied at load, such as `typedef`.
        directives: Vec<String>,

        /// CMSIS-SVD file whose registers are declared as volatile globals.
        svd: Option<PathBuf>,
    },

    /// Lifting code windows. The load skips the whole-image discovery walk.
    Decode,

    /// Walking every function of the program for the references of its instructions.
    ///
    /// The server walks once, starting when the program is opened, and answers [`Request::References`] with
    /// what the walk found so far.
    References {
        /// Address ranges of peripheral registers that no region maps.
        ///
        /// An access to one is a reference, as an access to mapped memory is.
        peripherals: Vec<std::ops::Range<u64>>,
    },
}

/// Answer to [`Open`].
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Opened {
    /// Seconds the load took.
    pub seconds: f64,

    /// Declarations the engine refused when it installed the types, with its reasons.
    pub refused: Vec<(String, String)>,
}

/// Request to a server.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub enum Request {
    Decompile(Decompile),
    Identify(Identify),
    SignatureRecords(SignatureRecords),
    WriteSignatures(WriteSignatures),

    /// Lifts the instructions of each window to raw p-code, in a single answer.
    ///
    /// A window ends at the first code unit that does not decode.
    Lift(Vec<Window>),

    /// Lists instructions as plain disassembly shows them.
    Disassemble(Window),

    /// Returns what the walk found since the previous request.
    ///
    /// The answer waits until the walk finishes another function, or ends.
    References {
        /// Function entry that the walk takes up next if it still waits in the queue.
        first: Option<u64>,
    },

    /// Stops the request with this envelope id.
    Cancel,
}

/// Answer of a server, in the variant of its [`Request`].
#[derive(Clone, Debug, Serialize, Deserialize)]
pub enum Answer {
    Decompiled(Box<Decompiled>),
    Identified(Identified),
    SignatureRecords(Vec<SignatureRecord>),
    SignaturesWritten(SignaturesWritten),
    /// The lifted windows of a [`Request::Lift`], in the order it listed them.
    Lifted(Vec<Lifted>),
    Disassembled(Vec<PlainInstruction>),
    References(WalkedReferences),
    Failed(Failure),
}

//
// MARK: References
//

/// References that the walk of a [`Purpose::References`] server found.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct WalkedReferences {
    /// References of the functions walked since the previous answer, or of the whole
    /// program if `complete`.
    pub references: Vec<InstructionReference>,

    /// If true, the walk ended and `references` replaces those of earlier answers.
    ///
    /// The walk settles some references only after it walked every function, and on
    /// 32-bit ARM it can walk a function again with another start, so earlier answers are
    /// provisional.
    pub complete: bool,

    /// Entries of the functions walked since the previous answer.
    pub entries: Vec<u64>,

    /// Instructions decoded since the previous answer.
    ///
    /// The walk decodes each instruction once, so when it has walked a function, every
    /// instruction reachable from its entry was in this or an earlier answer.
    pub instructions: Vec<WalkedInstruction>,

    /// Jump tables read since the previous answer.
    pub tables: Vec<WalkedTable>,
}

//
// MARK: Decompiling
//

/// Decompiles one function.
#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct Decompile {
    pub address: u64,

    /// Program-scoped directives (`prototype`, `data`) for this request only.
    pub program: Vec<String>,

    /// Function-scoped directives (`name`, `type`, `comment`, ...).
    pub function: Vec<String>,

    /// Print language, such as `rust-language`. `None` keeps the program's.
    pub language: Option<String>,

    /// Values split out of their variables.
    pub splits: Vec<Split>,

    /// Union fields forced at data-flow edges.
    pub facets: Vec<UnionField>,
}

/// Answer to [`Decompile`].
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Decompiled {
    /// Print language, such as `c-language`.
    pub language: String,

    /// Outcome of each directive of the request, program-scoped ones first, in order.
    pub directives: Vec<DirectiveOutcome>,

    /// For each split of the request, whether its value ended up in a variable of its own.
    pub splits: Vec<bool>,

    /// For each facet of the request, whether its field is the one read there.
    pub facets: Vec<bool>,

    /// Decompiled function, or the engine's reason it could not decompile it.
    pub function: Result<DecompiledFunction, String>,
}

/// Code of a decompiled function, with what the engine knows about it.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct DecompiledFunction {
    pub name: String,
    pub code: String,

    /// Byte ranges of the instructions the function decoded.
    pub ranges: Vec<(u64, u64)>,
    pub warnings: Vec<Warning>,
    pub line_mappings: Vec<LineMapping>,
    pub variables: Vec<Variable>,
    pub types: Vec<EngineType>,

    /// Verified token map of `code`. Empty with `tokens_error` if it could not be verified.
    pub tokens: Vec<Token>,
    pub tokens_error: Option<String>,
}

/// Analysis warning the code carries as a comment.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Warning {
    pub kind: String,
    pub message: String,
    pub line: Option<usize>,
    pub address: Option<u64>,
}

/// Outcome of one directive.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct DirectiveOutcome {
    pub directive: String,

    /// Engine status word, such as `applied`, `unused` or `rejected`.
    pub status: String,
    pub detail: Option<String>,

    /// If true, the directive stopped the decompile.
    pub fatal: bool,
}

/// Token of decompiled code: one-based line, UTF-16 column and length.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Token {
    pub line: usize,
    pub column: usize,
    pub length: usize,
    pub kind: TokenKind,
    pub text: String,
    pub address: Option<u64>,
    pub callee: Option<u64>,

    /// Index into [`DecompiledFunction::variables`].
    pub variable: Option<usize>,
    pub declaration: Option<Declaration>,

    /// Type name, or for a field the type that owns it.
    pub ty: Option<String>,

    /// For a field, its byte offset in a structure or its ordinal in a union.
    pub field: Option<i64>,

    /// Address of the global data the token names.
    pub global: Option<u64>,
    pub split: Option<Split>,
    pub facet: Option<UnionEdge>,
    pub constant: Option<Constant>,
    pub call: Option<CallSite>,
}

//
// MARK: Signatures
//

/// Names library functions at known function starts.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Identify {
    /// Function starts, with the name the caller already has for each, if any.
    pub functions: Vec<(u64, Option<String>)>,
    pub flirt: Vec<PathBuf>,
    pub fid: Vec<PathBuf>,

    /// Decode lanes for building the listing.
    pub lanes: usize,
}

/// Answer to [`Identify`].
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Identified {
    pub names: Vec<LibraryName>,

    /// What became of each signature file and each function-ID database.
    pub files: Vec<SignatureFile>,
}

/// Library name for a function.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct LibraryName {
    pub address: u64,
    pub name: String,
    pub by: Matcher,

    /// Signature file or database that matched.
    pub file: PathBuf,

    /// Library named in a FLIRT file header.
    pub library: Option<String>,
}

/// Kind of signature that names a function.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Matcher {
    Flirt,
    Fid,
}

/// Outcome for one signature file.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct SignatureFile {
    pub path: PathBuf,
    pub kind: Matcher,

    /// Why the file was not used, if it was not.
    pub unused: Option<String>,
}

/// Fingerprints the named functions.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct SignatureRecords {
    pub functions: Vec<(u64, String)>,
    pub lanes: usize,
}

/// Fingerprint and pattern of one named function.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct SignatureRecord {
    pub address: u64,
    pub name: String,

    /// Function-ID hashes. `None` for a function too short to hash.
    pub fid: Option<FidHashes>,

    /// FLIRT pattern as hex, with `..` for a variable byte. `None` for a function with too
    /// few fixed leading bytes.
    pub pattern: Option<String>,
}

/// Function-ID hashes of a function.
#[derive(Clone, Copy, Debug, Serialize, Deserialize)]
pub struct FidHashes {
    pub full_hash: u64,
    pub specific_hash: u64,
    pub code_unit_size: i16,
    pub specific_addl: u8,
    pub terminated: bool,
}

/// Writes signature files from [`SignatureRecord`]s.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct WriteSignatures {
    pub records: Vec<SignatureRecord>,
    pub flirt: Option<PathBuf>,
    pub fid: Option<PathBuf>,

    /// Library name written into the FLIRT header.
    pub library: String,
}

/// Answer to [`WriteSignatures`].
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct SignaturesWritten {
    pub fid_records: usize,
    pub flirt_modules: usize,

    /// Groups of names the FLIRT file left out because their functions have identical
    /// bytes.
    pub collisions: Vec<Vec<String>>,
}

//
// MARK: Decoding
//

/// Code window, from an input address.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Window {
    pub start: u64,

    /// Most instructions to list.
    pub count: Option<u32>,

    /// Most bytes to list.
    pub bytes: Option<u64>,
}

/// Lifted window of a [`Request::Lift`].
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Lifted {
    /// Address space names that [`crate::Varnode::space`] indexes.
    pub spaces: Vec<String>,
    pub instructions: Vec<Instruction>,

    /// P-code operations of all instructions, in order.
    ///
    /// A window lists them once instead of per instruction, so that a window of thousands of
    /// instructions does not take two allocations for each operation to send and receive.
    pub ops: Vec<Op>,

    /// Inputs of all operations in `ops`, in order.
    pub inputs: Vec<crate::Varnode>,

    /// Decode failure that ended the window, if one did.
    pub error: Option<DecodeError>,
    pub stop: Stop,

    /// If true, the window ended before the bounds the request asked for.
    pub truncated: bool,
    pub notes: Vec<String>,
}

/// Why a lifted window ended.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Stop {
    /// An instruction did not decode.
    DecodeError,

    /// The window listed as many instructions as it may.
    InstructionLimit,

    /// Mapped memory ended.
    MappedEnd,

    /// The window reached its byte bound.
    RangeEnd,
}

/// Lifted instruction.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Instruction {
    pub address: u64,
    pub bytes: Vec<u8>,
    pub mnemonic: String,
    pub operands: String,

    /// Number of p-code operations of the instruction in [`Lifted::ops`].
    ///
    /// The operations of each instruction follow those of the instruction before it.
    pub ops: u32,

    /// Context writes the lift committed, such as a Thumb `it` setting the condition of the
    /// next instructions. An instruction with no p-code and no commits does nothing.
    pub context_commits: u32,
}

/// Code unit that did not decode.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct DecodeError {
    pub address: u64,
    pub message: String,
}

/// Instruction as plain disassembly shows it, with a delay slot as its own instruction.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct PlainInstruction {
    pub address: u64,
    pub size: u64,
    pub mnemonic: String,
    pub operands: String,
}
